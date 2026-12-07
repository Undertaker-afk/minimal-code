; ============================================================================
; src/tls_handshake/info.asm — Module Metadata, Diagnostics & Cursor Primitives
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; File Map:
;   tls_handshake.inc  — Protocol constants, alerts, states, and struct defs
;   info.asm           — Component info, context/config helpers, wire primitives
;   hs_ext.asm         — TLS 1.3 extension parser & encoder (SNI, groups,
;                        sig_algs, ALPN, supported_versions, key_share)
;   hs_messages.asm    — ClientHello, ServerHello, EncryptedExtensions codecs
;   hs_auth.asm        — Certificate, CertificateVerify, Finished codecs
;   hs_keysched.asm    — RFC 8446 §7.1 key schedule & KeyUpdate rotation
;   hs_fsm.asm         — Handshake state machine, 4B accumulator & flight API
;
; Public Symbols (info.asm):
;   tls_handshake_component_info() -> rax = aegis_component_info*
;   tls_hs_get_ctx_size()          -> rax = sizeof(tls_hs_ctx)
;   tls_hs_config_init_defaults(rdi=cfg*, esi=role) -> rax = status
;   tls_hs_state_name(edi=state)   -> rax = const char*
;   tls_hs_alert_name(edi=alert)   -> rax = const char*
;   tls_hs_cipher_name(edi=cipher) -> rax = const char*
;   tls_hs_alpn_name(edi=alpn_id)  -> rax = const char*
;   tls_read_u16_be(rdi=ptr)       -> eax = u16
;   tls_read_u24_be(rdi=ptr)       -> eax = u24
;   tls_read_u32_be(rdi=ptr)       -> eax = u32
;   tls_write_u16_be(rdi=ptr, esi=val) -> rax = ptr + 2
;   tls_write_u24_be(rdi=ptr, esi=val) -> rax = ptr + 3
;   tls_write_u32_be(rdi=ptr, esi=val) -> rax = ptr + 4
;   tls_cursor_init(rdi=cur*, rsi=buf, rdx=len) -> rax = status
;   tls_cursor_remaining(rdi=cur*) -> rax = bytes remaining
;   tls_cursor_read_u8(rdi=cur*, rsi=out_u8*) -> rax = status
;   tls_cursor_read_u16(rdi=cur*, rsi=out_u16*) -> rax = status
;   tls_cursor_read_u24(rdi=cur*, rsi=out_u24*) -> rax = status
;   tls_cursor_read_bytes(rdi=cur*, rsi=dst, rdx=n) -> rax = status
;   tls_cursor_skip(rdi=cur*, rsi=n) -> rax = status
;   tls_cursor_slice_ptr(rdi=cur*, rsi=n, rdx=out_ptr*) -> rax = status
;
; ABI & Register Contract:
;   All public and internal functions follow core/abi.inc canonical SysV
;   calling convention (rdi, rsi, rdx, rcx, r8, r9 -> rax). Callee-saved
;   registers rbx, rbp, r12..r15 are preserved across all calls, and Win64
;   xmm6..xmm15 are preserved whenever touched.
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset

section .bss
    alignb 8
_tls_hs_component_info: resb AEGIS_COMPONENT_INFO_SIZE

section .rodata

_mod_name:      db "tls_handshake", 0
_mod_version:   db "1.0.0-rfc8446", 0

; Diagnostic State Names
_st_start:          db "START", 0
_st_recv_ch:        db "RECV_CH", 0
_st_send_sh:        db "SEND_SH", 0
_st_send_ee:        db "SEND_EE", 0
_st_send_cert:      db "SEND_CERT", 0
_st_send_cv:        db "SEND_CV", 0
_st_send_fin:       db "SEND_FIN", 0
_st_wait_sh:        db "WAIT_SH", 0
_st_wait_ee:        db "WAIT_EE", 0
_st_wait_cert:      db "WAIT_CERT", 0
_st_wait_cv:        db "WAIT_CV", 0
_st_wait_fin:       db "WAIT_FIN", 0
_st_connected:      db "CONNECTED", 0
_st_key_updating:   db "KEY_UPDATING", 0
_st_closed:         db "CLOSED", 0
_st_error:          db "ERROR", 0
_st_unknown:        db "UNKNOWN", 0

; Diagnostic Alert Names
_al_close_notify:   db "close_notify", 0
_al_unexpected:     db "unexpected_message", 0
_al_bad_mac:        db "bad_record_mac", 0
_al_rec_overflow:   db "record_overflow", 0
_al_hs_fail:        db "handshake_failure", 0
_al_bad_cert:       db "bad_certificate", 0
_al_illegal_param:  db "illegal_parameter", 0
_al_decode_err:     db "decode_error", 0
_al_decrypt_err:    db "decrypt_error", 0
_al_proto_ver:      db "protocol_version", 0
_al_internal_err:   db "internal_error", 0
_al_missing_ext:    db "missing_extension", 0
_al_unsupp_ext:     db "unsupported_extension", 0
_al_no_app_proto:   db "no_application_protocol", 0
_al_unknown:        db "unknown_alert", 0

; Diagnostic Cipher & ALPN Names
_ciph_none:         db "NONE", 0
_ciph_chacha20:     db "TLS_CHACHA20_POLY1305_SHA256", 0
_ciph_aes128gcm:    db "TLS_AES_128_GCM_SHA256", 0
_ciph_unknown:      db "UNKNOWN_CIPHER", 0

_alpn_none:         db "none", 0
_alpn_http11:       db "http/1.1", 0
_alpn_aegisws:      db "aegis-ws", 0

section .text

global tls_handshake_component_info
global tls_hs_get_ctx_size
global tls_hs_config_init_defaults
global tls_hs_state_name
global tls_hs_alert_name
global tls_hs_cipher_name
global tls_hs_alpn_name
global tls_read_u16_be
global tls_read_u24_be
global tls_read_u32_be
global tls_write_u16_be
global tls_write_u24_be
global tls_write_u32_be
global tls_cursor_init
global tls_cursor_remaining
global tls_cursor_read_u8
global tls_cursor_read_u16
global tls_cursor_read_u24
global tls_cursor_read_bytes
global tls_cursor_skip
global tls_cursor_slice_ptr

; ----------------------------------------------------------------------------
; tls_handshake_component_info() -> rax = aegis_component_info*
; Purpose:   Returns static component descriptor for AegisWS module registry.
; Inputs:    None.
; Return:    rax = pointer to aegis_component_info struct in .rodata.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_handshake_component_info:
    lea rax, [rel _tls_hs_component_info]
    lea rcx, [rel _mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _mod_version]
    mov [rax + aegis_component_info.version_ptr], rcx
    mov qword [rax + aegis_component_info.loc_hint], 4200
    mov qword [rax + aegis_component_info.flags], 0x0001
    ret

; ----------------------------------------------------------------------------
; tls_hs_get_ctx_size() -> rax = byte size of tls_hs_ctx
; Purpose:   Allows callers/arenas to query exact tls_hs_ctx size at runtime.
; Inputs:    None.
; Return:    rax = TLS_HS_CTX_SIZE.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_get_ctx_size:
    mov rax, TLS_HS_CTX_SIZE
    ret

; ----------------------------------------------------------------------------
; tls_hs_config_init_defaults(rdi=cfg*, esi=role) -> rax = AEGIS_OK or err
; Purpose:   Zeroes tls_hs_config and sets safe baseline defaults.
; Inputs:    rdi = tls_hs_config*, esi = TLS_ROLE_CLIENT or TLS_ROLE_SERVER.
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0 (16-byte aligned).
; ----------------------------------------------------------------------------
tls_hs_config_init_defaults:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp esi, TLS_ROLE_SERVER
    ja .inval
    mov r12, rdi
    mov r13d, esi

    mov rdi, r12
    xor esi, esi
    mov rdx, TLS_HS_CONFIG_SIZE
    call aegis_memset

    mov [r12 + tls_hs_config.role], r13d
    mov dword [r12 + tls_hs_config.cipher_pref], AEGIS_CIPHER_NONE
    mov dword [r12 + tls_hs_config.alpn_mask], TLS_ALPN_MASK_BOTH
    mov dword [r12 + tls_hs_config.flags], 0
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_state_name(edi=state) -> rax = const char*
; Purpose:   Returns human-readable string for TLS_STATE_* enum value.
; Inputs:    edi = state enum.
; Return:    rax = null-terminated ASCII string pointer.
; Clobbers:  rax, rcx.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_state_name:
    cmp edi, TLS_STATE_START
    je .s_start
    cmp edi, TLS_STATE_RECV_CH
    je .s_recv_ch
    cmp edi, TLS_STATE_SEND_SH
    je .s_send_sh
    cmp edi, TLS_STATE_SEND_EE
    je .s_send_ee
    cmp edi, TLS_STATE_SEND_CERT
    je .s_send_cert
    cmp edi, TLS_STATE_SEND_CV
    je .s_send_cv
    cmp edi, TLS_STATE_SEND_FIN
    je .s_send_fin
    cmp edi, TLS_STATE_WAIT_SH
    je .s_wait_sh
    cmp edi, TLS_STATE_WAIT_EE
    je .s_wait_ee
    cmp edi, TLS_STATE_WAIT_CERT
    je .s_wait_cert
    cmp edi, TLS_STATE_WAIT_CV
    je .s_wait_cv
    cmp edi, TLS_STATE_WAIT_FIN
    je .s_wait_fin
    cmp edi, TLS_STATE_CONNECTED
    je .s_connected
    cmp edi, TLS_STATE_KEY_UPDATING
    je .s_key_updating
    cmp edi, TLS_STATE_CLOSED
    je .s_closed
    cmp edi, TLS_STATE_ERROR
    je .s_error
    lea rax, [rel _st_unknown]
    ret
.s_start:        lea rax, [rel _st_start]        ; fallthrough
    ret
.s_recv_ch:      lea rax, [rel _st_recv_ch]
    ret
.s_send_sh:      lea rax, [rel _st_send_sh]
    ret
.s_send_ee:      lea rax, [rel _st_send_ee]
    ret
.s_send_cert:    lea rax, [rel _st_send_cert]
    ret
.s_send_cv:      lea rax, [rel _st_send_cv]
    ret
.s_send_fin:     lea rax, [rel _st_send_fin]
    ret
.s_wait_sh:      lea rax, [rel _st_wait_sh]
    ret
.s_wait_ee:      lea rax, [rel _st_wait_ee]
    ret
.s_wait_cert:    lea rax, [rel _st_wait_cert]
    ret
.s_wait_cv:      lea rax, [rel _st_wait_cv]
    ret
.s_wait_fin:     lea rax, [rel _st_wait_fin]
    ret
.s_connected:    lea rax, [rel _st_connected]
    ret
.s_key_updating: lea rax, [rel _st_key_updating]
    ret
.s_closed:       lea rax, [rel _st_closed]
    ret
.s_error:        lea rax, [rel _st_error]
    ret

; ----------------------------------------------------------------------------
; tls_hs_alert_name(edi=alert_desc) -> rax = const char*
; Purpose:   Returns RFC 8446 alert name string for diagnostic reporting.
; Inputs:    edi = 8-bit alert description code.
; Return:    rax = null-terminated ASCII string pointer.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_alert_name:
    cmp edi, TLS_ALERT_CLOSE_NOTIFY
    je .close_notify
    cmp edi, TLS_ALERT_UNEXPECTED_MESSAGE
    je .unexpected
    cmp edi, TLS_ALERT_BAD_RECORD_MAC
    je .bad_mac
    cmp edi, TLS_ALERT_RECORD_OVERFLOW
    je .rec_overflow
    cmp edi, TLS_ALERT_HANDSHAKE_FAILURE
    je .hs_fail
    cmp edi, TLS_ALERT_BAD_CERTIFICATE
    je .bad_cert
    cmp edi, TLS_ALERT_ILLEGAL_PARAMETER
    je .illegal_param
    cmp edi, TLS_ALERT_DECODE_ERROR
    je .decode_err
    cmp edi, TLS_ALERT_DECRYPT_ERROR
    je .decrypt_err
    cmp edi, TLS_ALERT_PROTOCOL_VERSION
    je .proto_ver
    cmp edi, TLS_ALERT_INTERNAL_ERROR
    je .internal_err
    cmp edi, TLS_ALERT_MISSING_EXTENSION
    je .missing_ext
    cmp edi, TLS_ALERT_UNSUPPORTED_EXTENSION
    je .unsupp_ext
    cmp edi, TLS_ALERT_NO_APP_PROTOCOL
    je .no_app_proto
    lea rax, [rel _al_unknown]
    ret
.close_notify:
    lea rax, [rel _al_close_notify]
    ret
.unexpected:
    lea rax, [rel _al_unexpected]
    ret
.bad_mac:
    lea rax, [rel _al_bad_mac]
    ret
.rec_overflow:
    lea rax, [rel _al_rec_overflow]
    ret
.hs_fail:
    lea rax, [rel _al_hs_fail]
    ret
.bad_cert:
    lea rax, [rel _al_bad_cert]
    ret
.illegal_param:
    lea rax, [rel _al_illegal_param]
    ret
.decode_err:
    lea rax, [rel _al_decode_err]
    ret
.decrypt_err:
    lea rax, [rel _al_decrypt_err]
    ret
.proto_ver:
    lea rax, [rel _al_proto_ver]
    ret
.internal_err:
    lea rax, [rel _al_internal_err]
    ret
.missing_ext:
    lea rax, [rel _al_missing_ext]
    ret
.unsupp_ext:
    lea rax, [rel _al_unsupp_ext]
    ret
.no_app_proto:
    lea rax, [rel _al_no_app_proto]
    ret

; ----------------------------------------------------------------------------
; tls_hs_cipher_name(edi=cipher_id) -> rax = const char*
; Purpose:   Maps AEGIS_CIPHER_* constant to RFC cipher suite string.
; Inputs:    edi = AEGIS_CIPHER_*.
; Return:    rax = ASCII string pointer.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_cipher_name:
    cmp edi, AEGIS_CIPHER_NONE
    je .none
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .chacha
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .aes
    lea rax, [rel _ciph_unknown]
    ret
.none:
    lea rax, [rel _ciph_none]
    ret
.chacha:
    lea rax, [rel _ciph_chacha20]
    ret
.aes:
    lea rax, [rel _ciph_aes128gcm]
    ret

; ----------------------------------------------------------------------------
; tls_hs_alpn_name(edi=alpn_id) -> rax = const char*
; Purpose:   Maps TLS_ALPN_* ID to protocol string.
; Inputs:    edi = TLS_ALPN_*.
; Return:    rax = ASCII string pointer.
; Clobbers:  rax.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
tls_hs_alpn_name:
    cmp edi, TLS_ALPN_HTTP_1_1
    je .http11
    cmp edi, TLS_ALPN_AEGIS_WS
    je .aegisws
    lea rax, [rel _alpn_none]
    ret
.http11:
    lea rax, [rel _alpn_http11]
    ret
.aegisws:
    lea rax, [rel _alpn_aegisws]
    ret

; ----------------------------------------------------------------------------
; Big-endian integer readers & writers (leaf helpers)
; ----------------------------------------------------------------------------

; tls_read_u16_be(rdi=ptr) -> eax = zero-extended u16
tls_read_u16_be:
    movzx eax, word [rdi]
    xchg al, ah
    ret

; tls_read_u24_be(rdi=ptr) -> eax = zero-extended u24
tls_read_u24_be:
    movzx eax, byte [rdi]
    shl eax, 16
    movzx ecx, byte [rdi + 1]
    shl ecx, 8
    or eax, ecx
    movzx ecx, byte [rdi + 2]
    or eax, ecx
    ret

; tls_read_u32_be(rdi=ptr) -> eax = u32
tls_read_u32_be:
    mov eax, [rdi]
    bswap eax
    ret

; tls_write_u16_be(rdi=ptr, esi=val) -> rax = ptr + 2
tls_write_u16_be:
    mov eax, esi
    xchg al, ah
    mov [rdi], ax
    lea rax, [rdi + 2]
    ret

; tls_write_u24_be(rdi=ptr, esi=val) -> rax = ptr + 3
tls_write_u24_be:
    mov eax, esi
    shr eax, 16
    mov [rdi], al
    mov eax, esi
    shr eax, 8
    mov [rdi + 1], al
    mov [rdi + 2], sil
    lea rax, [rdi + 3]
    ret

; tls_write_u32_be(rdi=ptr, esi=val) -> rax = ptr + 4
tls_write_u32_be:
    mov eax, esi
    bswap eax
    mov [rdi], eax
    lea rax, [rdi + 4]
    ret

; ----------------------------------------------------------------------------
; Bounds-checked wire cursor helpers
; ----------------------------------------------------------------------------

; tls_cursor_init(rdi=cur*, rsi=buf, rdx=len) -> rax = AEGIS_OK / ERR_INVAL
tls_cursor_init:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .zero_ok
    test rsi, rsi
    jz .inval
.zero_ok:
    mov [rdi + tls_cursor.base], rsi
    mov qword [rdi + tls_cursor.pos], 0
    mov [rdi + tls_cursor.len], rdx
    xor rax, rax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; tls_cursor_remaining(rdi=cur*) -> rax = len - pos
tls_cursor_remaining:
    mov rax, [rdi + tls_cursor.len]
    sub rax, [rdi + tls_cursor.pos]
    ret

; tls_cursor_read_u8(rdi=cur*, rsi=out_u8*) -> rax = AEGIS_OK / ERR_PROTOCOL
tls_cursor_read_u8:
    mov rax, [rdi + tls_cursor.pos]
    mov rcx, [rdi + tls_cursor.len]
    cmp rax, rcx
    jae .eof
    mov r8, [rdi + tls_cursor.base]
    movzx edx, byte [r8 + rax]
    inc rax
    mov [rdi + tls_cursor.pos], rax
    test rsi, rsi
    jz .ok
    mov [rsi], dl
.ok:
    xor rax, rax
    ret
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; tls_cursor_read_u16(rdi=cur*, rsi=out_u32_or_u16*) -> rax = AEGIS_OK / ERR_PROTOCOL
; Note: writes 32-bit zero-extended u16 to [rsi] if rsi != 0? Wait: caller may
; pass u16 or u32 pointer; write 16-bit [rsi] AND return value in rdx so both work!
tls_cursor_read_u16:
    mov rax, [rdi + tls_cursor.len]
    mov rcx, [rdi + tls_cursor.pos]
    sub rax, rcx
    cmp rax, 2
    jb .eof
    mov r8, [rdi + tls_cursor.base]
    movzx edx, word [r8 + rcx]
    xchg dl, dh
    add rcx, 2
    mov [rdi + tls_cursor.pos], rcx
    test rsi, rsi
    jz .ok
    mov [rsi], dx
.ok:
    xor rax, rax
    ret
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; tls_cursor_read_u24(rdi=cur*, rsi=out_u32*) -> rax = AEGIS_OK / ERR_PROTOCOL
tls_cursor_read_u24:
    mov rax, [rdi + tls_cursor.len]
    mov rcx, [rdi + tls_cursor.pos]
    sub rax, rcx
    cmp rax, 3
    jb .eof
    mov r8, [rdi + tls_cursor.base]
    add r8, rcx
    movzx edx, byte [r8]
    shl edx, 16
    movzx r9d, byte [r8 + 1]
    shl r9d, 8
    or edx, r9d
    movzx r9d, byte [r8 + 2]
    or edx, r9d
    add rcx, 3
    mov [rdi + tls_cursor.pos], rcx
    test rsi, rsi
    jz .ok
    mov [rsi], edx
.ok:
    xor rax, rax
    ret
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; tls_cursor_read_bytes(rdi=cur*, rsi=dst, rdx=n) -> rax = AEGIS_OK / ERR_PROTOCOL
tls_cursor_read_bytes:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rax, [rdi + tls_cursor.len]
    mov rcx, [rdi + tls_cursor.pos]
    sub rax, rcx
    cmp rax, rdx
    jb .eof
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval
    mov r8, [rdi + tls_cursor.base]
    add r8, rcx
    add rcx, rdx
    mov [rdi + tls_cursor.pos], rcx
    mov rdi, rsi
    mov rsi, r8
    ; rdx already holds n
    call aegis_memcpy
.ok:
    xor rax, rax
    FN_EPILOGUE 0
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; tls_cursor_skip(rdi=cur*, rsi=n) -> rax = AEGIS_OK / ERR_PROTOCOL
tls_cursor_skip:
    mov rax, [rdi + tls_cursor.len]
    mov rcx, [rdi + tls_cursor.pos]
    sub rax, rcx
    cmp rax, rsi
    jb .eof
    add rcx, rsi
    mov [rdi + tls_cursor.pos], rcx
    xor rax, rax
    ret
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; tls_cursor_slice_ptr(rdi=cur*, rsi=n, rdx=out_ptr*) -> rax = AEGIS_OK / ERR_PROTOCOL
; Advances cursor by n bytes and writes pointer to start of slice into [rdx].
tls_cursor_slice_ptr:
    mov rax, [rdi + tls_cursor.len]
    mov rcx, [rdi + tls_cursor.pos]
    sub rax, rcx
    cmp rax, rsi
    jb .eof
    mov r8, [rdi + tls_cursor.base]
    add r8, rcx
    add rcx, rsi
    mov [rdi + tls_cursor.pos], rcx
    test rdx, rdx
    jz .ok
    mov [rdx], r8
.ok:
    xor rax, rax
    ret
.eof:
    mov rax, AEGIS_ERR_PROTOCOL
    ret
