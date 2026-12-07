; ============================================================================
; tls_record/record_alert.asm — TLS 1.3 Alerts, Diagnostics & CCS Skip
; ============================================================================
; Implements RFC 8446 §6 Alert Protocol and §5 middlebox ChangeCipherSpec skip:
;   - Plaintext & encrypted alert builders/parsers
;   - RFC 8446 §6 fatality rules (all alerts except close_notify/user_canceled
;     are fatal in TLS 1.3)
;   - Canonical mapping from AEGIS_ERR_* codes to TLS AlertDescription
;   - Middlebox compatibility CCS (14 03 03 00 01 01) detector & ring skipper
;   - Record layer statistics & last-alert diagnostics
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "tls_record.inc"

extern aegis_memcpy
extern aegis_zeroize
extern aegis_ring_avail_read
extern aegis_ring_peek
extern aegis_ring_consume

extern tls_record_hdr_write
extern tls_record_ring_peek_hdr
extern tls_record_seal

section .text
global tls_alert_build_payload
global tls_alert_parse_payload
global tls_alert_is_fatal
global tls_alert_for_error
global tls_alert_build_plaintext_record
global tls_alert_seal
global tls_alert_seal_for_error
global tls_record_is_ccs
global tls_record_skip_ccs_ring
global tls_record_last_alert
global tls_record_get_stats
global tls_record_reset_stats

; ----------------------------------------------------------------------------
; tls_alert_build_payload(edi=level, esi=desc, rdx=out2) -> rax = 2 or err
; Purpose  : Write a 2-byte TLS Alert payload [level, description].
; Inputs   : edi = TLS_ALERT_LEVEL_WARNING (1) or TLS_ALERT_LEVEL_FATAL (2)
;            esi = u8 alert description
;            rdx = uint8_t* out2
; Return   : rax = 2 (TLS_REC_ALERT_LEN) or AEGIS_ERR_INVAL
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_alert_build_payload:
    test rdx, rdx
    jz .inval
    cmp edi, TLS_ALERT_LEVEL_WARNING
    jb .inval
    cmp edi, TLS_ALERT_LEVEL_FATAL
    ja .inval
    mov [rdx + 0], dil
    mov [rdx + 1], sil
    mov rax, TLS_REC_ALERT_LEN
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_alert_parse_payload(rdi=buf, rsi=len, rdx=out_level, rcx=out_desc) -> rax
; Purpose  : Parse and validate a 2-byte TLS Alert payload.
; Inputs   : rdi = const uint8_t* buf
;            rsi = size_t len
;            rdx = uint8_t* out_level (nullable)
;            rcx = uint8_t* out_desc (nullable)
; Return   : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_PROTOCOL
; Clobbered: r8
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_alert_parse_payload:
    test rdi, rdi
    jz .inval
    cmp rsi, TLS_REC_ALERT_LEN
    jne .proto
    movzx eax, byte [rdi + 0]
    cmp eax, TLS_ALERT_LEVEL_WARNING
    jb .proto
    cmp eax, TLS_ALERT_LEVEL_FATAL
    ja .proto
    movzx r8d, byte [rdi + 1]
    test rdx, rdx
    jz .skip_lvl
    mov [rdx], al
.skip_lvl:
    test rcx, rcx
    jz .ok
    mov [rcx], r8b
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; ----------------------------------------------------------------------------
; tls_alert_is_fatal(edi=level, esi=desc) -> rax = 1 or 0
; Purpose  : Determine whether an alert is fatal under RFC 8446 §6:
;            level == fatal (2) OR description not in {close_notify, user_canceled}.
; Inputs   : edi = u8 alert level
;            esi = u8 alert description
; Return   : rax = 1 if fatal, 0 if non-fatal warning
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_alert_is_fatal:
    cmp edi, TLS_ALERT_LEVEL_FATAL
    je .fatal
    cmp esi, TLS_ALERT_CLOSE_NOTIFY
    je .warn
    cmp esi, TLS_ALERT_USER_CANCELED
    je .warn
.fatal:
    mov eax, 1
    ret
.warn:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; tls_alert_for_error(edi=err_code, rsi=out_level, rdx=out_desc) -> rax = status
; Purpose  : Map an AegisWS negative error code to the corresponding RFC 8446
;            alert (level, description).
; Inputs   : edi = i32/i64 AEGIS_ERR_* code
;            rsi = uint8_t* out_level
;            rdx = uint8_t* out_desc
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx, r8
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_alert_for_error:
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov ecx, TLS_ALERT_LEVEL_FATAL
    cmp edi, AEGIS_ERR_RECORD_OVERFLOW
    je .overflow
    cmp edi, AEGIS_ERR_TOO_LARGE
    je .overflow
    cmp edi, AEGIS_ERR_BAD_MAC
    je .bad_mac
    cmp edi, AEGIS_ERR_PROTOCOL
    je .unexp
    cmp edi, AEGIS_ERR_UNSUPPORTED
    je .illegal
    cmp edi, AEGIS_ERR_CLOSED
    je .close
    ; Default (including AEGIS_ERR_SEQ_LIMIT, AEGIS_ERR_BAD_STATE, etc.)
    mov r8d, TLS_ALERT_INTERNAL_ERROR
    jmp .store

.overflow:
    mov r8d, TLS_ALERT_RECORD_OVERFLOW
    jmp .store
.bad_mac:
    mov r8d, TLS_ALERT_BAD_RECORD_MAC
    jmp .store
.unexp:
    mov r8d, TLS_ALERT_UNEXPECTED_MESSAGE
    jmp .store
.illegal:
    mov r8d, TLS_ALERT_ILLEGAL_PARAMETER
    jmp .store
.close:
    mov ecx, TLS_ALERT_LEVEL_WARNING
    mov r8d, TLS_ALERT_CLOSE_NOTIFY

.store:
    mov [rsi], cl
    mov [rdx], r8b
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_alert_build_plaintext_record(edi=level, esi=desc, rdx=out_buf, rcx=out_cap)
; Purpose  : Build a 7-byte unencrypted TLS Alert record (5B hdr + 2B alert).
; Inputs   : edi = u8 level
;            esi = u8 desc
;            rdx = uint8_t* out_buf
;            rcx = size_t out_cap
; Return   : rax = 7 or AEGIS_ERR_INVAL / AEGIS_ERR_NOMEM
; Clobbered: r8, r9
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_alert_build_plaintext_record:
    FN_PROLOGUE 16
    test rdx, rdx
    jz .inval
    cmp rcx, TLS_REC_HDR_BYTES + TLS_REC_ALERT_LEN
    jb .nomem

    mov r12d, edi           ; level
    mov r13d, esi           ; desc
    mov r14, rdx            ; out_buf

    mov edi, r12d
    mov esi, r13d
    lea rdx, [r14 + TLS_REC_HDR_BYTES]
    call tls_alert_build_payload
    test rax, rax
    js .done

    mov edi, TLS_CT_ALERT
    mov esi, TLS_VER_TLS12
    mov edx, TLS_REC_ALERT_LEN
    mov rcx, r14
    call tls_record_hdr_write
    test rax, rax
    js .done

    mov rax, TLS_REC_HDR_BYTES + TLS_REC_ALERT_LEN
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_alert_seal(rdi=ctx, esi=level, edx=desc, rcx=out_buf, r8=out_cap) -> rax
; Purpose  : Build and seal (or emit plaintext in epoch 0) a TLS Alert record,
;            recording alert diagnostics and updating closed/fatal flags.
; Inputs   : rdi = tls_record_ctx*
;            esi = u8 level
;            edx = u8 desc
;            rcx = uint8_t* out_buf
;            r8  = size_t out_cap
; Return   : rax = wire record length or negative error
; Clobbered: r9, r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_alert_seal:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13d, esi           ; level
    mov r14d, edx           ; desc
    mov r15, rcx            ; out_buf
    mov rbx, r8             ; out_cap

    mov edi, r13d
    mov esi, r14d
    lea rdx, [rbp + 0]
    call tls_alert_build_payload
    test rax, rax
    js .done

    mov rdi, r12
    mov esi, TLS_CT_ALERT
    lea rdx, [rbp + 0]
    mov rcx, TLS_REC_ALERT_LEN
    mov r8, r15
    mov r9, rbx
    call tls_record_seal
    test rax, rax
    js .done
    mov rbx, rax            ; wire_len

    mov [r12 + tls_record_ctx.last_alert_level], r13b
    mov [r12 + tls_record_ctx.last_alert_desc], r14b
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.alerts_sent]

    cmp r14d, TLS_ALERT_CLOSE_NOTIFY
    jne .chk_fatal
    or qword [r12 + tls_record_ctx.flags], TLS_CTX_F_CLOSED_TX
    jmp .ok

.chk_fatal:
    mov edi, r13d
    mov esi, r14d
    call tls_alert_is_fatal
    test eax, eax
    jz .ok
    or qword [r12 + tls_record_ctx.flags], TLS_CTX_F_FATAL_ERR

.ok:
    mov rax, rbx
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_alert_seal_for_error(rdi=ctx, esi=err_code, rdx=out_buf, rcx=out_cap)
; Purpose  : Map err_code to a TLS alert and seal it using tls_alert_seal.
; Inputs   : rdi = tls_record_ctx*
;            esi = i32/i64 AEGIS_ERR_*
;            rdx = uint8_t* out_buf
;            rcx = size_t out_cap
; Return   : rax = wire record length or negative error
; Clobbered: r8..r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_alert_seal_for_error:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13d, esi
    mov r14, rdx
    mov r15, rcx

    mov [r12 + tls_record_ctx.last_error], rsi

    mov edi, r13d
    lea rsi, [rbp + 0]      ; level
    lea rdx, [rbp + 1]      ; desc
    call tls_alert_for_error
    test rax, rax
    js .done

    mov rdi, r12
    movzx esi, byte [rbp + 0]
    movzx edx, byte [rbp + 1]
    mov rcx, r14
    mov r8, r15
    call tls_alert_seal
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_is_ccs(rdi=hdr, rsi=payload, rdx=plen) -> rax = 1 or 0
; Purpose  : Check whether a parsed header + payload is a valid TLS 1.3
;            middlebox compatibility ChangeCipherSpec (14 03 03 00 01 01).
; Inputs   : rdi = const tls_record_hdr*
;            rsi = const uint8_t* payload
;            rdx = size_t plen
; Return   : rax = 1 if valid CCS, 0 otherwise
; Clobbered: rcx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_is_ccs:
    xor eax, eax
    test rdi, rdi
    jz .no
    test rsi, rsi
    jz .no
    cmp byte [rdi + tls_record_hdr.content_type], TLS_CT_CHANGE_CIPHER_SPEC
    jne .no
    cmp word [rdi + tls_record_hdr.legacy_ver], TLS_VER_TLS12
    jne .no
    cmp word [rdi + tls_record_hdr.length], TLS_REC_CCS_LEN
    jne .no
    cmp rdx, TLS_REC_CCS_LEN
    jb .no
    cmp byte [rsi + 0], TLS_REC_CCS_BYTE
    jne .no
    mov eax, 1
.no:
    ret

; ----------------------------------------------------------------------------
; tls_record_skip_ccs_ring(rdi=ctx, rsi=ring) -> rax = skipped_count or err
; Purpose  : Consume any leading TLS 1.3 middlebox ChangeCipherSpec records
;            (6 bytes: 14 03 03 00 01 01) from ring, respecting ctx.max_ccs.
; Inputs   : rdi = tls_record_ctx*
;            rsi = aegis_ring*
; Return   : rax = number of CCS records skipped (>= 0) or negative error
; Clobbered: rcx, rdx, r8..r11
; Stack    : 32 bytes local (hdr16 + byte1)
; ----------------------------------------------------------------------------
tls_record_skip_ccs_ring:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; ring
    xor r14d, r14d          ; skipped = 0

    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_ALLOW_CCS
    jz .done

.loop:
    mov rdi, r13
    call aegis_ring_avail_read
    cmp rax, TLS_REC_HDR_BYTES + TLS_REC_CCS_LEN
    jb .done

    mov rdi, r13
    lea rsi, [rbp + 0]
    call tls_record_ring_peek_hdr
    test rax, rax
    js .done

    cmp byte [rbp + 0 + tls_record_hdr.content_type], TLS_CT_CHANGE_CIPHER_SPEC
    jne .done
    cmp word [rbp + 0 + tls_record_hdr.legacy_ver], TLS_VER_TLS12
    jne .proto
    cmp word [rbp + 0 + tls_record_hdr.length], TLS_REC_CCS_LEN
    jne .proto

    ; Peek the 1-byte CCS payload at offset 5
    mov rdi, r13
    lea rsi, [rbp + 16]
    mov rdx, 1
    mov rcx, TLS_REC_HDR_BYTES
    call aegis_ring_peek
    cmp rax, 1
    jne .done
    cmp byte [rbp + 16], TLS_REC_CCS_BYTE
    jne .proto

    mov eax, [r12 + tls_record_ctx.rx_acc + tls_stream_acc.ccs_streak]
    cmp eax, [r12 + tls_record_ctx.max_ccs]
    jae .proto

    ; Consume 6 bytes
    mov rdi, r13
    mov rsi, TLS_REC_HDR_BYTES + TLS_REC_CCS_LEN
    call aegis_ring_consume
    cmp rax, TLS_REC_HDR_BYTES + TLS_REC_CCS_LEN
    jne .io_err

    inc dword [r12 + tls_record_ctx.rx_acc + tls_stream_acc.ccs_streak]
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.ccs_skipped]
    inc r14
    jmp .loop

.done:
    mov rax, r14
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32
.io_err:
    mov rax, AEGIS_ERR_IO
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_record_last_alert(rdi=ctx, rsi=out_level, rdx=out_desc) -> rax = status
; Purpose  : Retrieve the last alert level & description recorded on ctx.
; ----------------------------------------------------------------------------
tls_record_last_alert:
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .skip_lvl
    mov al, [rdi + tls_record_ctx.last_alert_level]
    mov [rsi], al
.skip_lvl:
    test rdx, rdx
    jz .ok
    mov al, [rdi + tls_record_ctx.last_alert_desc]
    mov [rdx], al
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_get_stats(rdi=ctx, rsi=stats_out) -> rax = status
; Purpose  : Copy tls_record_stats (64 bytes) from ctx into stats_out.
; ----------------------------------------------------------------------------
tls_record_get_stats:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    lea rax, [rdi + tls_record_ctx.stats]
    mov rdi, rsi
    mov rsi, rax
    mov rdx, TLS_RECORD_STATS_SIZE
    call aegis_memcpy
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_reset_stats(rdi=ctx) -> rax = status
; Purpose  : Zeroize tls_record_stats counters on ctx.
; ----------------------------------------------------------------------------
tls_record_reset_stats:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    lea rdi, [rdi + tls_record_ctx.stats]
    mov rsi, TLS_RECORD_STATS_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
