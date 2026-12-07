; ============================================================================
; reencrypt/policy_transform.asm — Policy Redaction, Compression & UTF-8 DFA
; ============================================================================
; Implements:
;   - Policy configuration & callback registration (redact_cb, compress_cb)
;   - Streaming header/bearer/cookie/api-key redaction filter
;   - Compression toggle hook (deflate <-> raw via compress_cb, RSV1 updates)
;   - Incremental RFC 3629 UTF-8 DFA validator (Bjoern Hoehrmann state table)
;   - RFC 6455 §5.5.1 / §7.4 Close frame status code & reason validation
; ============================================================================
default rel

%include "abi.inc"
%include "reencrypt.inc"

extern aegis_memcpy
extern aegis_memset
extern reenc_validate_bridge
extern _reenc_audit_emit

section .rodata
; ----------------------------------------------------------------------------
; RFC 3629 UTF-8 DFA Tables (Bjoern Hoehrmann)
;   Byte classes 0..11, States 0 (ACCEPT), 12 (REJECT), 24..96 (intermediate)
; ----------------------------------------------------------------------------
_utf8_dfa:
    ; Byte-to-class map (256 bytes)
    db  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
    db  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
    db  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
    db  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,  0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
    db  1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,  9,9,9,9,9,9,9,9,9,9,9,9,9,9,9,9
    db  7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,  7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7
    db  8,8,2,2,2,2,2,2,2,2,2,2,2,2,2,2,  2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2
    db 10,3,3,3,3,3,3,3,3,3,3,3,3,4,3,3, 11,6,6,6,5,8,8,8,8,8,8,8,8,8,8,8

    ; State transition table (9 states x 12 classes; row offset = state)
    db  0,12,24,36,60,96,84,12,12,12,48,72 ; state  0: ACCEPT
    db 12,12,12,12,12,12,12,12,12,12,12,12 ; state 12: REJECT
    db 12, 0,12,12,12,12,12, 0,12, 0,12,12 ; state 24: one continuation byte left
    db 12,24,12,12,12,12,12,24,12,24,12,12 ; state 36: two continuation bytes left
    db 12,12,12,12,12,12,12,24,12,12,12,12 ; state 48: after E0 (A0..BF only)
    db 12,24,12,12,12,12,12,12,12,24,12,12 ; state 60: after ED (80..9F only, no surrogates)
    db 12,12,12,12,12,12,12,36,12,36,12,12 ; state 72: after F0 (90..BF only)
    db 12,36,12,12,12,12,12,36,12,36,12,12 ; state 84: after F1..F3 (80..BF)
    db 12,36,12,12,12,12,12,12,12,12,12,12 ; state 96: after F4 (80..8F only)

; Lowercase header/token prefixes for case-insensitive redaction scan
_pat_auth:      db "authorization:", 0
_pat_pauth:     db "proxy-authorization:", 0
_pat_cookie:    db "cookie:", 0
_pat_apikey:    db "x-api-key:", 0
_pat_bearer:    db "bearer ", 0

section .text
global reenc_policy_init
global reenc_policy_set_redact_cb
global reenc_policy_set_compress_cb
global reenc_policy_redact_headers
global reenc_policy_apply_ws
global reenc_ws_utf8_validate_step
global reenc_ws_validate_close

; ----------------------------------------------------------------------------
; _reenc_ci_match(rdi=haystack, rsi=avail, rdx=pattern_lc_nul) -> eax = len or 0
; Internal leaf helper: case-insensitive ASCII prefix match against lowercase pattern.
; ----------------------------------------------------------------------------
_reenc_ci_match:
    xor ecx, ecx
.loop:
    movzx r8d, byte [rdx + rcx]
    test r8d, r8d
    jz .matched
    cmp rcx, rsi
    jae .no_match
    movzx eax, byte [rdi + rcx]
    ; ASCII fold uppercase A..Z -> a..z
    cmp al, 'A'
    jb .cmp_char
    cmp al, 'Z'
    ja .cmp_char
    add al, 32
.cmp_char:
    cmp eax, r8d
    jne .no_match
    inc rcx
    jmp .loop
.matched:
    mov eax, ecx
    ret
.no_match:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; reenc_policy_init(rdi=cfg*, rsi=flags) -> status
; Purpose : Initialize a standalone reenc_policy_cfg struct with safe defaults.
; Inputs  : rdi = reenc_policy_cfg*, rsi = REENC_POL_FLAG_*
; Return  : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_policy_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13, rsi

    mov rdi, r12
    xor esi, esi
    mov rdx, REENC_POLICY_CFG_SIZE
    call aegis_memset

    mov [r12 + reenc_policy_cfg.flags], r13
    mov byte [r12 + reenc_policy_cfg.redact_char], '*'
    mov byte [r12 + reenc_policy_cfg.comp_mode], REENC_COMP_PASSTHROUGH
    mov qword [r12 + reenc_policy_cfg.min_compress_bytes], 64
    mov qword [r12 + reenc_policy_cfg.max_frame_bytes], (16 * 1024 * 1024)
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_policy_set_redact_cb(rdi=bridge*, rsi=cb, rdx=ctx) -> status
; Purpose : Register or clear streaming payload redaction/inspection callback.
; Inputs  : rdi = bridge*, rsi = redact_cb (or NULL), rdx = opaque ctx
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_policy_set_redact_cb:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    call reenc_validate_bridge
    test rax, rax
    jnz .done
    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_cb], r13
    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_ctx], r14
    xor eax, eax
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_policy_set_compress_cb(rdi=bridge*, rsi=cb, rdx=ctx,
;                              rcx=min_bytes, r8=mode) -> status
; Purpose : Configure compression toggle callback (deflate <-> raw).
; Inputs  : rdi = bridge*, rsi = compress_cb, rdx = ctx, rcx = min_bytes, r8b = REENC_COMP_*
; Return  : rax = AEGIS_OK or negative error
; Clobbers: rax
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_policy_set_compress_cb:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    call reenc_validate_bridge
    test rax, rax
    jnz .done
    cmp bl, REENC_COMP_STRIP_IF_SMALL
    ja .inval

    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.compress_cb], r13
    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.compress_ctx], r14
    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.min_compress_bytes], r15
    mov [r12 + reenc_bridge.policy + reenc_policy_cfg.comp_mode], bl
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_policy_redact_headers(rdi=buf, rsi=len, rdx=out_buf, rcx=out_cap,
;                             r8=redact_char, r9=out_count*) -> out_len/err
; Purpose : Scan payload for Authorization / Proxy-Authorization / Cookie /
;           X-Api-Key / Bearer tokens and overwrite secret values with redact_char.
;           Supports in-place operation (out_buf == buf) or copy.
; Inputs  : rdi = input ptr, rsi = input len, rdx = out_buf, rcx = out_cap,
;           r8b = replacement char (0 => '*'), r9 = u64* out_redactions (opt)
; Return  : rax = out_len (>= 0) or negative error (AEGIS_ERR_INVAL / OVERFLOW)
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 0
; ----------------------------------------------------------------------------
reenc_policy_redact_headers:
    FN_PROLOGUE 0
    test rdx, rdx
    jz .inval
    cmp rcx, rsi
    jb .overflow
    test rsi, rsi
    jz .zero_len
    test rdi, rdi
    jz .inval

    mov r12, rdx                    ; out_buf
    mov r13, rsi                    ; len
    mov r14b, r8b
    test r14b, r14b
    jnz .have_char
    mov r14b, '*'
.have_char:
    mov r15, r9                     ; out_count*

    ; Copy input to out_buf if out_buf != buf
    cmp r12, rdi
    je .scan_start
    mov rcx, rdx                    ; save out_buf
    mov rdx, r13                    ; len
    mov rsi, rdi                    ; src = buf
    mov rdi, r12                    ; dst = out_buf
    call aegis_memcpy

.scan_start:
    xor ebx, ebx                    ; redaction count = 0
    xor r9, r9                      ; cursor i = 0

.scan_loop:
    cmp r9, r13
    jae .done

    lea rdi, [r12 + r9]
    mov rsi, r13
    sub rsi, r9

    ; Check "authorization:"
    lea rdx, [rel _pat_auth]
    call _reenc_ci_match
    test eax, eax
    jnz .found_hdr

    ; Check "proxy-authorization:"
    lea rdx, [rel _pat_pauth]
    call _reenc_ci_match
    test eax, eax
    jnz .found_hdr

    ; Check "cookie:"
    lea rdx, [rel _pat_cookie]
    call _reenc_ci_match
    test eax, eax
    jnz .found_hdr

    ; Check "x-api-key:"
    lea rdx, [rel _pat_apikey]
    call _reenc_ci_match
    test eax, eax
    jnz .found_hdr

    ; Check "bearer "
    lea rdx, [rel _pat_bearer]
    call _reenc_ci_match
    test eax, eax
    jnz .found_hdr

    inc r9
    jmp .scan_loop

.found_hdr:
    mov eax, eax
    add r9, rax                     ; advance past prefix

    ; Skip optional horizontal whitespace (' ' or '\t')
.skip_ws:
    cmp r9, r13
    jae .done
    mov al, [r12 + r9]
    cmp al, ' '
    je .adv_ws
    cmp al, 9
    je .adv_ws
    jmp .mask_val
.adv_ws:
    inc r9
    jmp .skip_ws

.mask_val:
    xor r10d, r10d                  ; masked_any = 0
.mask_loop:
    cmp r9, r13
    jae .end_mask
    mov al, [r12 + r9]
    cmp al, 13                      ; '\r'
    je .end_mask
    cmp al, 10                      ; '\n'
    je .end_mask
    cmp al, '"'
    je .end_mask
    cmp al, ';'
    je .end_mask
    cmp al, ','
    je .end_mask
    mov [r12 + r9], r14b
    mov r10d, 1
    inc r9
    jmp .mask_loop

.end_mask:
    add rbx, r10
    jmp .scan_loop

.done:
    test r15, r15
    jz .ret_len
    mov [r15], rbx
.ret_len:
    mov rax, r13
    FN_EPILOGUE 0
.zero_len:
    test r9, r9
    jz .ret_zero
    mov qword [r9], 0
.ret_zero:
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; reenc_policy_apply_ws(rdi=bridge*, rsi=ws_meta*, rdx=in_ptr, rcx=in_len,
;                       r8=out_ptr, r9=out_cap, [rsp+8]=out_len*) -> action/err
; Purpose : Apply configured compression toggle, header/bearer redaction, and
;           custom redact_cb to an inbound WebSocket payload before Session B seal.
; Inputs  : rdi = bridge*, rsi = ws_meta*, rdx = in_ptr, rcx = in_len,
;           r8 = out_ptr, r9 = out_cap, [rbp+96] = u64* out_len (7th arg above FN_PROLOGUE 32)
; Return  : rax = REENC_POL_ALLOW/MODIFY/DROP/CLOSE, or negative error
; Clobbers: rax, rcx, rdx, rdi, rsi, r8..r11
; Stack   : FN_PROLOGUE 32 (locals: [rbp+0]=redact_cnt, [rbp+8]=cb_out_len,
;                             [rbp+16]=cur_in, [rbp+24]=cur_len)
; ----------------------------------------------------------------------------
reenc_policy_apply_ws:
    FN_PROLOGUE 32
    mov r12, rdi                    ; bridge*
    mov r13, rsi                    ; ws_meta*
    mov r14, rdx                    ; in_ptr
    mov r15, rcx                    ; in_len
    mov rbx, r8                     ; out_ptr
    mov [rbp + 16], r14             ; cur_in = in_ptr
    mov [rbp + 24], r15             ; cur_len = in_len

    call reenc_validate_bridge
    test rax, rax
    jnz .err_ret

    test r13, r13
    jz .inval
    test rbx, rbx
    jz .inval
    mov r10, [rbp + 96]             ; out_len* (7th arg)
    test r10, r10
    jz .inval

    ; Check max_frame_bytes policy limit
    mov rax, [r12 + reenc_bridge.policy + reenc_policy_cfg.max_frame_bytes]
    test rax, rax
    jz .check_comp
    cmp r15, rax
    jbe .check_comp
    mov rax, AEGIS_ERR_TOO_LARGE
    jmp .err_ret

.check_comp:
    xor eax, eax
    mov qword [rbp + 0], 0          ; modified = 0

    ; Compression toggle hook (if REENC_FLAG_ALLOW_COMP_TOGGLE & compress_cb != NULL)
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_ALLOW_COMP_TOGGLE
    jz .check_redact
    mov r11, [r12 + reenc_bridge.policy + reenc_policy_cfg.compress_cb]
    test r11, r11
    jz .check_redact

    movzx eax, byte [r12 + reenc_bridge.policy + reenc_policy_cfg.comp_mode]
    cmp al, REENC_COMP_PASSTHROUGH
    je .check_redact
    cmp al, REENC_COMP_FORCE_DECOMPRESS
    je .do_decomp
    cmp al, REENC_COMP_FORCE_COMPRESS
    je .do_comp
    cmp al, REENC_COMP_STRIP_IF_SMALL
    jne .check_redact
    ; Strip compression if RSV1=1 and payload < min_compress_bytes
    test byte [r13 + reenc_ws_meta.rsv], 0x04
    jz .check_redact
    mov rcx, [r12 + reenc_bridge.policy + reenc_policy_cfg.min_compress_bytes]
    cmp r15, rcx
    jae .check_redact
    jmp .do_decomp

.do_decomp:
    test byte [r13 + reenc_ws_meta.rsv], 0x04
    jz .check_redact                ; already uncompressed
    mov rdi, [r12 + reenc_bridge.policy + reenc_policy_cfg.compress_ctx]
    mov rsi, REENC_COMP_OP_DECOMPRESS
    mov rdx, [rbp + 16]
    mov rcx, [rbp + 24]
    mov r8, rbx
    ; r9 still holds out_cap? Wait: save out_cap in [rbp+8] first!
    jmp .comp_call_prep

.do_comp:
    test byte [r13 + reenc_ws_meta.rsv], 0x04
    jnz .check_redact               ; already compressed
    mov rcx, [r12 + reenc_bridge.policy + reenc_policy_cfg.min_compress_bytes]
    cmp r15, rcx
    jb .check_redact
    mov rsi, REENC_COMP_OP_COMPRESS

.comp_call_prep:
    ; Save out_cap in r14 temporarily (we have cur_in in [rbp+16])
    push r9                         ; stack alignment: save out_cap
    sub rsp, 8                      ; 16-byte aligned
    mov rdi, [r12 + reenc_bridge.policy + reenc_policy_cfg.compress_ctx]
    ; rsi already set to REENC_COMP_OP_*
    mov rdx, [rbp + 16]
    mov rcx, [rbp + 24]
    mov r8, rbx
    ; r9 = out_cap
    call r11
    add rsp, 8
    pop r9
    test rax, rax
    js .err_ret

    mov [rbp + 16], rbx             ; cur_in = out_ptr
    mov [rbp + 24], rax             ; cur_len = compressed/decompressed len
    mov qword [rbp + 0], 1          ; modified = 1
    ; Toggle RSV1 bit in ws_meta
    xor byte [r13 + reenc_ws_meta.rsv], 0x04

.check_redact:
    ; Built-in bearer/auth header redaction if REENC_FLAG_REDACT_BEARER
    test qword [r12 + reenc_bridge.flags], REENC_FLAG_REDACT_BEARER
    jz .check_custom_cb

    push r9
    sub rsp, 8
    mov rdi, [rbp + 16]
    mov rsi, [rbp + 24]
    mov rdx, rbx
    mov rcx, r9
    movzx r8d, byte [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_char]
    lea r9, [rbp + 8]               ; redaction count output
    call reenc_policy_redact_headers
    add rsp, 8
    pop r9
    test rax, rax
    js .err_ret

    mov [rbp + 16], rbx
    mov [rbp + 24], rax
    mov rcx, [rbp + 8]
    test rcx, rcx
    jz .check_custom_cb
    add [r12 + reenc_bridge.stats + reenc_stats.policy_redactions], rcx
    mov qword [rbp + 0], 1

    push r9
    sub rsp, 8
    mov rdi, r12
    mov rsi, REENC_AUDIT_EVT_REDACTION
    mov rdx, rcx
    mov rcx, [rbp + 24]
    call _reenc_audit_emit
    add rsp, 8
    pop r9

.check_custom_cb:
    mov rax, [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_cb]
    test rax, rax
    jz .finalize

    lea r10, [rbp + 8]              ; &cb_out_len
    mov [r10], r9
    push r9
    push r10                        ; 7th arg [rsp+8] after call push
    mov rdi, [r12 + reenc_bridge.policy + reenc_policy_cfg.redact_ctx]
    mov rsi, r13
    mov rdx, [rbp + 16]
    mov rcx, [rbp + 24]
    mov r8, rbx
    ; r9 = out_cap
    call rax
    add rsp, 8
    pop r9

    cmp rax, REENC_POL_DROP
    je .ret_action
    cmp rax, REENC_POL_CLOSE
    je .ret_action
    cmp rax, 0
    jl .err_ret
    cmp rax, REENC_POL_MODIFY
    jne .finalize
    mov rcx, [rbp + 8]
    mov [rbp + 24], rcx
    mov [rbp + 16], rbx
    mov qword [rbp + 0], 1
    inc qword [r12 + reenc_bridge.stats + reenc_stats.policy_redactions]

.finalize:
    mov rcx, [rbp + 24]             ; final len
    cmp rcx, r9
    ja .overflow
    ; Copy to out_ptr if cur_in != out_ptr
    mov rsi, [rbp + 16]
    cmp rsi, rbx
    je .write_len
    test rcx, rcx
    jz .write_len
    mov rdi, rbx
    mov rdx, rcx
    call aegis_memcpy
    mov rcx, [rbp + 24]

.write_len:
    mov r10, [rbp + 96]
    mov [r10], rcx
    mov rax, REENC_POL_ALLOW
    cmp qword [rbp + 0], 0
    je .ret_action
    mov rax, REENC_POL_MODIFY

.ret_action:
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_ret:
    FN_EPILOGUE 32
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; reenc_ws_utf8_validate_step(rdi=state_ptr*, rsi=buf, rdx=len) -> status
; Purpose : Incremental RFC 3629 UTF-8 DFA validator across streaming chunks.
;           Caller initializes *state_ptr = REENC_UTF8_ACCEPT (0) at message start
;           and verifies *state_ptr == REENC_UTF8_ACCEPT when FIN=1 completes.
; Inputs  : rdi = u32* state_ptr, rsi = bytes, rdx = len
; Return  : rax = AEGIS_OK or AEGIS_ERR_UTF8 / AEGIS_ERR_INVAL
; Clobbers: rax, rcx, r8, r9, r10
; Stack   : leaf, 0 bytes
; ----------------------------------------------------------------------------
reenc_ws_utf8_validate_step:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok_empty
    test rsi, rsi
    jz .inval

    mov r8d, [rdi]                  ; current DFA state
    cmp r8d, 96
    ja .utf8_err
    lea r9, [rel _utf8_dfa]         ; byte class table [0..255]
    lea r10, [r9 + 256]             ; transition table
    xor rcx, rcx

.loop:
    cmp rcx, rdx
    jae .done
    movzx eax, byte [rsi + rcx]
    movzx eax, byte [r9 + rax]      ; byte class (0..11)
    add eax, r8d
    movzx r8d, byte [r10 + rax]     ; next state
    cmp r8d, 12                     ; REJECT state?
    je .utf8_err
    inc rcx
    jmp .loop

.done:
    mov [rdi], r8d
.ok_empty:
    xor eax, eax
    ret
.utf8_err:
    mov dword [rdi], 12
    mov rax, AEGIS_ERR_UTF8
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; reenc_ws_validate_close(rdi=buf, rsi=len) -> status
; Purpose : Validate RFC 6455 §5.5.1 / §7.4 Close frame payload (code + UTF-8).
; Inputs  : rdi = close payload, rsi = payload length (0..125)
; Return  : rax = AEGIS_OK, AEGIS_ERR_PROTOCOL, AEGIS_ERR_UTF8, or AEGIS_ERR_INVAL
; Clobbers: rax, rcx, rdx, r8, r9, r10
; Stack   : FN_PROLOGUE 16 (local utf8_state at [rbp+0])
; ----------------------------------------------------------------------------
reenc_ws_validate_close:
    FN_PROLOGUE 16
    test rsi, rsi
    jz .ok
    test rdi, rdi
    jz .inval
    cmp rsi, 1
    je .proto
    cmp rsi, REENC_WS_CTRL_MAX_LEN
    ja .proto

    ; Decode 16-bit big-endian status code
    movzx eax, word [rdi]
    xchg al, ah
    ; Valid RFC 6455 close codes: 1000..1003, 1007..1011, 3000..4999
    cmp eax, 1000
    jb .proto
    cmp eax, 1003
    jbe .check_reason
    cmp eax, 1007
    jb .proto
    cmp eax, 1011
    jbe .check_reason
    cmp eax, 3000
    jb .proto
    cmp eax, 4999
    ja .proto

.check_reason:
    cmp rsi, 2
    je .ok
    mov dword [rbp + 0], REENC_UTF8_ACCEPT
    lea rcx, [rdi + 2]
    lea rdx, [rsi - 2]
    mov rsi, rcx
    lea rdi, [rbp + 0]
    call reenc_ws_utf8_validate_step
    test rax, rax
    jnz .done
    cmp dword [rbp + 0], REENC_UTF8_ACCEPT
    jne .utf8_err

.ok:
    xor eax, eax
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16
.utf8_err:
    mov rax, AEGIS_ERR_UTF8
    FN_EPILOGUE 16
