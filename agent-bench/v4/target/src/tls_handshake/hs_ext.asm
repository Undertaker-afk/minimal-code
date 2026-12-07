; ============================================================================
; src/tls_handshake/hs_ext.asm — TLS 1.3 Extension Parser & Encoder
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Implements RFC 8446 §4.2, RFC 6066 (SNI), and RFC 7301 (ALPN) extension
; parsing and serialization with strict bounds checking, duplicate extension
; rejection, and trailing-byte rejection.
;
; Supported Extensions:
;   0x0000  server_name (SNI)
;   0x000a  supported_groups (requires x25519 = 0x001d)
;   0x000d  signature_algorithms (requires ed25519 = 0x0807)
;   0x0010  application_layer_protocol_negotiation ("http/1.1", "aegis-ws")
;   0x002b  supported_versions (requires TLS 1.3 = 0x0304)
;   0x0033  key_share (32-byte X25519 public key)
;
; Public Symbols:
;   tls_hs_ext_view_init(rdi=view*, esi=msg_type) -> rax = status
;   tls_hs_parse_extensions(rdi=ctx*, rsi=buf, rdx=len, ecx=msg_type,
;                           r8=view*) -> rax = status
;   tls_hs_negotiate_alpn(rdi=ctx*, rsi=view*) -> rax = status
;   tls_hs_encode_ch_extensions(rdi=ctx*, rsi=out, rdx=cap,
;                               rcx=out_len*) -> rax = status
;   tls_hs_encode_sh_extensions(rdi=ctx*, rsi=out, rdx=cap,
;                               rcx=out_len*) -> rax = status
;   tls_hs_encode_ee_extensions(rdi=ctx*, rsi=out, rdx=cap,
;                               rcx=out_len*) -> rax = status
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_memcmp
extern tls_read_u16_be
extern tls_write_u16_be
extern tls_cursor_init
extern tls_cursor_remaining
extern tls_cursor_read_u8
extern tls_cursor_read_u16
extern tls_cursor_read_bytes
extern tls_cursor_skip
extern tls_cursor_slice_ptr
extern tls_hs_set_alert

section .rodata

_str_http11:    db "http/1.1"
%define STR_HTTP11_LEN 8

_str_aegisws:   db "aegis-ws"
%define STR_AEGISWS_LEN 8

section .text

global tls_hs_ext_view_init
global tls_hs_parse_extensions
global tls_hs_negotiate_alpn
global tls_hs_encode_ch_extensions
global tls_hs_encode_sh_extensions
global tls_hs_encode_ee_extensions

; Maximum number of distinct extension types tracked for duplicate detection
%define MAX_SEEN_EXT_TYPES 32

; ----------------------------------------------------------------------------
; tls_hs_ext_view_init(rdi=view*, esi=msg_type) -> rax = AEGIS_OK / ERR_INVAL
; Purpose:   Zeroes tls_ext_view and records the handshake message type context.
; Inputs:    rdi = tls_ext_view*, esi = TLS_HS_* message type.
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_ext_view_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    mov r13d, esi

    mov rdi, r12
    xor esi, esi
    mov rdx, TLS_EXT_VIEW_SIZE
    call aegis_memset

    mov [r12 + tls_ext_view.msg_type_ctx], r13d
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _ext_record_seen(rdi=seen_arr*, rsi=seen_cnt*, edx=ext_type) -> rax=0 / err
; Purpose:   Checks if 16-bit extension type was already seen in this message;
;            if not, records it. Rejects duplicates with AEGIS_ERR_PROTOCOL.
; Inputs:    rdi = uint16_t seen_arr[MAX_SEEN_EXT_TYPES]
;            rsi = uint32_t* seen_cnt
;            edx = uint16_t ext_type
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_PROTOCOL (-7).
; Clobbers:  rax, rcx, r8, r9.
; Stack:     Leaf function, 0 bytes.
; ----------------------------------------------------------------------------
_ext_record_seen:
    mov ecx, [rsi]
    xor r8d, r8d
.scan:
    cmp r8d, ecx
    jae .not_seen
    movzx r9d, word [rdi + r8 * 2]
    cmp r9d, edx
    je .duplicate
    inc r8d
    jmp .scan
.not_seen:
    cmp ecx, MAX_SEEN_EXT_TYPES
    jae .too_many
    mov [rdi + rcx * 2], dx
    inc ecx
    mov [rsi], ecx
    xor rax, rax
    ret
.duplicate:
.too_many:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; ----------------------------------------------------------------------------
; _parse_ext_sni(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax = status
; Purpose:   Parses SNI extension (0x0000) in ClientHello or EncryptedExtensions.
;            In EncryptedExtensions, SNI MUST be empty (len == 0).
;            In ClientHello: ServerNameList { u16 list_len; ServerName[...] }.
; Inputs:    rdi = tls_hs_ctx*, rsi = ext payload, rdx = ext len, rcx = view*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32 (local tls_cursor).
; ----------------------------------------------------------------------------
_parse_ext_sni:
    FN_PROLOGUE 32
    mov r12, rdi            ; ctx
    mov r13, rcx            ; view
    mov r14, rsi            ; payload ptr
    mov r15, rdx            ; payload len

    ; Check if EncryptedExtensions (empty SNI ack allowed)
    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_ENCRYPTED_EXTENSIONS
    jne .ch_sni
    test r15, r15
    jnz .decode_err
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SNI
    xor rax, rax
    FN_EPILOGUE 32

.ch_sni:
    ; Minimum ClientHello SNI: u16 list_len(2) + u8 type(1) + u16 name_len(2) + 1B
    cmp r15, 6
    jb .decode_err

    lea rdi, [rbp]          ; tls_cursor
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    ; Read u16 list_len
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]

    ; Must equal remaining bytes exactly (no trailing bytes)
    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err
    test rbx, rbx
    jz .decode_err

    ; Read name_type (u8) — must be TLS_SNI_HOST_NAME (0)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx eax, byte [rbp + 24]
    cmp eax, TLS_SNI_HOST_NAME
    jne .illegal_param

    ; Read host_name_len (u16)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]
    test ebx, ebx
    jz .decode_err
    cmp ebx, TLS_HS_SNI_MAX_LEN
    ja .decode_err

    ; Slice pointer to hostname
    lea rdi, [rbp]
    mov rsi, rbx
    lea rdx, [rbp + 24]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    ; Ensure no trailing unparsed bytes after first host_name entry
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jnz .decode_err

    mov rax, [rbp + 24]
    mov [r13 + tls_ext_view.sni_ptr], rax
    mov [r13 + tls_ext_view.sni_len], rbx
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SNI
    xor rax, rax
    FN_EPILOGUE 32

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _parse_ext_supported_groups(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax
; Purpose:   Parses supported_groups (0x000a) and checks for X25519 (0x001d).
; Inputs:    rdi = ctx*, rsi = payload, rdx = len, rcx = view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32.
; ----------------------------------------------------------------------------
_parse_ext_supported_groups:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rcx
    mov r14, rsi
    mov r15, rdx

    ; Only valid in ClientHello
    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_CLIENT_HELLO
    jne .illegal_param

    cmp r15, 4
    jb .decode_err

    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]

    ; Must be non-zero, even, and match remaining bytes
    test ebx, ebx
    jz .decode_err
    test ebx, 1
    jnz .decode_err

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

.group_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .done

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_GROUP_X25519
    jne .group_loop
    mov dword [r13 + tls_ext_view.has_x25519], 1
    jmp .group_loop

.done:
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SUPPORTED_GROUPS
    xor rax, rax
    FN_EPILOGUE 32

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _parse_ext_sig_algs(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax = status
; Purpose:   Parses signature_algorithms (0x000d) and checks for Ed25519 (0x0807).
; Inputs:    rdi = ctx*, rsi = payload, rdx = len, rcx = view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32.
; ----------------------------------------------------------------------------
_parse_ext_sig_algs:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rcx
    mov r14, rsi
    mov r15, rdx

    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_CLIENT_HELLO
    jne .illegal_param

    cmp r15, 4
    jb .decode_err

    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]

    test ebx, ebx
    jz .decode_err
    test ebx, 1
    jnz .decode_err

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

.sig_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .done

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_SIG_ED25519
    jne .sig_loop
    mov dword [r13 + tls_ext_view.has_ed25519], 1
    jmp .sig_loop

.done:
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SIG_ALGS
    xor rax, rax
    FN_EPILOGUE 32

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _parse_ext_alpn(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax = status
; Purpose:   Parses ALPN extension (0x0010). Recognizes "http/1.1" and
;            "aegis-ws". Rejects empty protocol names or trailing bytes.
;            In EncryptedExtensions, requires exactly 1 protocol name.
; Inputs:    rdi = ctx*, rsi = payload, rdx = len, rcx = view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48 (cursor + counters).
; ----------------------------------------------------------------------------
_parse_ext_alpn:
    FN_PROLOGUE 48
    mov r12, rdi            ; ctx
    mov r13, rcx            ; view
    mov r14, rsi            ; payload
    mov r15, rdx            ; len

    ; Minimum: u16 list_len(2) + u8 proto_len(1) + 1B
    cmp r15, 4
    jb .decode_err

    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]
    test ebx, ebx
    jz .decode_err

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

    ; Entry count in [rbp + 32]
    mov dword [rbp + 32], 0

.proto_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .loop_done

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx r14d, byte [rbp + 24] ; proto_len
    test r14d, r14d
    jz .decode_err              ; empty ALPN string forbidden by RFC 7301

    lea rdi, [rbp]
    mov rsi, r14
    lea rdx, [rbp + 40]         ; proto_ptr
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    inc dword [rbp + 32]
    mov r15, [rbp + 40]         ; proto_ptr

    ; Save first/last raw pointer for EncryptedExtensions
    mov [r13 + tls_ext_view.alpn_raw_ptr], r15
    mov [r13 + tls_ext_view.alpn_raw_len], r14

    ; Check "http/1.1"
    cmp r14d, STR_HTTP11_LEN
    jne .check_aegisws
    mov rdi, r15
    lea rsi, [rel _str_http11]
    mov rdx, STR_HTTP11_LEN
    call aegis_memcmp
    test rax, rax
    jnz .check_aegisws
    or dword [r13 + tls_ext_view.alpn_offer_mask], TLS_ALPN_MASK_HTTP_1_1
    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_ENCRYPTED_EXTENSIONS
    jne .proto_loop
    mov dword [r13 + tls_ext_view.alpn_selected], TLS_ALPN_HTTP_1_1
    jmp .proto_loop

.check_aegisws:
    cmp r14d, STR_AEGISWS_LEN
    jne .proto_loop
    mov rdi, r15
    lea rsi, [rel _str_aegisws]
    mov rdx, STR_AEGISWS_LEN
    call aegis_memcmp
    test rax, rax
    jnz .proto_loop
    or dword [r13 + tls_ext_view.alpn_offer_mask], TLS_ALPN_MASK_AEGIS_WS
    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_ENCRYPTED_EXTENSIONS
    jne .proto_loop
    mov dword [r13 + tls_ext_view.alpn_selected], TLS_ALPN_AEGIS_WS
    jmp .proto_loop

.loop_done:
    ; In EncryptedExtensions, RFC 7301 requires exactly 1 protocol entry
    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_ENCRYPTED_EXTENSIONS
    jne .ok
    cmp dword [rbp + 32], 1
    jne .decode_err
    cmp dword [r13 + tls_ext_view.alpn_selected], TLS_ALPN_NONE
    je .illegal_param

.ok:
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_ALPN
    xor rax, rax
    FN_EPILOGUE 48

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 48

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; _parse_ext_supported_versions(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax
; Purpose:   Parses supported_versions (0x002b).
;            In ClientHello: u8 list_len (even, >= 2) + u16 versions[].
;            In ServerHello: exact u16 selected_version (must be 0x0304).
; Inputs:    rdi = ctx*, rsi = payload, rdx = len, rcx = view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32.
; ----------------------------------------------------------------------------
_parse_ext_supported_versions:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rcx
    mov r14, rsi
    mov r15, rdx

    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_SERVER_HELLO
    je .sh_ver
    cmp eax, TLS_HS_CLIENT_HELLO
    jne .illegal_param

    ; ClientHello: u8 len + at least 2 bytes
    cmp r15, 3
    jb .decode_err

    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx ebx, byte [rbp + 24]
    test ebx, ebx
    jz .decode_err
    test ebx, 1
    jnz .decode_err

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

.ver_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .ch_done

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_VERSION_1_3
    jne .ver_loop
    mov dword [r13 + tls_ext_view.supported_versions_ok], 1
    jmp .ver_loop

.ch_done:
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SUPPORTED_VERSIONS
    xor rax, rax
    FN_EPILOGUE 32

.sh_ver:
    cmp r15, 2
    jne .decode_err
    mov rdi, r14
    call tls_read_u16_be
    cmp eax, TLS_VERSION_1_3
    jne .proto_ver
    mov dword [r13 + tls_ext_view.supported_versions_ok], 1
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_SUPPORTED_VERSIONS
    xor rax, rax
    FN_EPILOGUE 32

.proto_ver:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_PROTOCOL_VERSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; _parse_ext_key_share(rdi=ctx*, rsi=ptr, rdx=len, rcx=view*) -> rax = status
; Purpose:   Parses key_share (0x0033) for ClientHello (client_shares list) or
;            ServerHello (single KeyShareEntry). Extracts 32-byte X25519 key.
; Inputs:    rdi = ctx*, rsi = payload, rdx = len, rcx = view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32.
; ----------------------------------------------------------------------------
_parse_ext_key_share:
    FN_PROLOGUE 32
    mov r12, rdi
    mov r13, rcx
    mov r14, rsi
    mov r15, rdx

    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

    mov eax, [r13 + tls_ext_view.msg_type_ctx]
    cmp eax, TLS_HS_SERVER_HELLO
    je .sh_ks
    cmp eax, TLS_HS_CLIENT_HELLO
    jne .illegal_param

    ; ClientHello: u16 client_shares_len
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx ebx, word [rbp + 24]

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

.ks_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .done

    ; KeyShareEntry: u16 group, u16 key_exchange_len, opaque key_exchange
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r14d, word [rbp + 24] ; group

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24] ; key_len
    test r15d, r15d
    jz .decode_err

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 24]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    cmp r14d, TLS_GROUP_X25519
    jne .ks_loop
    cmp r15d, TLS_HS_X25519_KEY_LEN
    jne .illegal_param

    ; Reject duplicate X25519 key_share entry
    cmp dword [r13 + tls_ext_view.has_key_share], 0
    jne .illegal_param

    lea rdi, [r13 + tls_ext_view.key_share_pub]
    mov rsi, [rbp + 24]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy
    mov dword [r13 + tls_ext_view.has_key_share], 1
    jmp .ks_loop

.sh_ks:
    ; ServerHello: single KeyShareEntry (u16 group, u16 len, bytes[len])
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r14d, word [rbp + 24]

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24]

    cmp r14d, TLS_GROUP_X25519
    jne .illegal_param
    cmp r15d, TLS_HS_X25519_KEY_LEN
    jne .illegal_param

    lea rdi, [r13 + tls_ext_view.key_share_pub]
    lea rdi, [rbp]
    mov rsi, TLS_HS_X25519_KEY_LEN
    lea rdx, [rbp + 24]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    ; No trailing bytes allowed in ServerHello key_share
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jnz .decode_err

    lea rdi, [r13 + tls_ext_view.key_share_pub]
    mov rsi, [rbp + 24]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy
    mov dword [r13 + tls_ext_view.has_key_share], 1

.done:
    or dword [r13 + tls_ext_view.present_mask], TLS_EXT_BIT_KEY_SHARE
    xor rax, rax
    FN_EPILOGUE 32

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_parse_extensions(rdi=ctx*, rsi=buf, rdx=len, ecx=msg_type, r8=view*)
; Purpose:   Parses a TLS 1.3 extension block (raw extension entries without
;            outer u16 length prefix). Rejects duplicates, truncated entries,
;            and trailing unparsed bytes.
; Inputs:    rdi = tls_hs_ctx*
;            rsi = extension bytes pointer
;            rdx = extension bytes length
;            ecx = TLS_HS_* message type
;            r8  = tls_ext_view* output
; Return:    rax = AEGIS_OK (0) or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 112 (cursor + seen_types[32] + seen_cnt + scratch).
; ----------------------------------------------------------------------------
tls_hs_parse_extensions:
    FN_PROLOGUE 112
    test rdi, rdi
    jz .inval
    test r8, r8
    jz .inval
    test rdx, rdx
    jz .empty_check
    test rsi, rsi
    jz .inval

.empty_check:
    mov r12, rdi            ; ctx
    mov r13, r8             ; view
    mov r14, rsi            ; buf
    mov r15, rdx            ; len
    mov ebx, ecx            ; msg_type

    ; Initialize view
    mov rdi, r13
    mov esi, ebx
    call tls_hs_ext_view_init
    test rax, rax
    js .ret_err

    ; Zero seen_cnt at [rbp + 96]
    mov dword [rbp + 96], 0

    ; Initialize cursor at [rbp + 0..23]
    lea rdi, [rbp]
    mov rsi, r14
    mov rdx, r15
    call tls_cursor_init
    test rax, rax
    js .decode_err

.ext_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .loop_done

    ; Need at least 4 bytes (u16 type + u16 len)
    cmp rax, 4
    jb .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 100]    ; ext_type (u16)
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 104]    ; ext_len (u16)
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err

    movzx edx, word [rbp + 100]
    lea rdi, [rbp + 32]     ; seen_arr[32] (64 bytes: 32..95)
    lea rsi, [rbp + 96]     ; seen_cnt
    call _ext_record_seen
    test rax, rax
    js .decode_err

    movzx esi, word [rbp + 104] ; ext_len
    lea rdi, [rbp]
    lea rdx, [rbp + 24]     ; ext_ptr
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    movzx eax, word [rbp + 100]
    mov rdi, r12
    mov rsi, [rbp + 24]
    movzx rdx, word [rbp + 104]
    mov rcx, r13

    cmp eax, TLS_EXT_SERVER_NAME
    je .do_sni
    cmp eax, TLS_EXT_SUPPORTED_GROUPS
    je .do_groups
    cmp eax, TLS_EXT_SIGNATURE_ALGORITHMS
    je .do_sigalgs
    cmp eax, TLS_EXT_ALPN
    je .do_alpn
    cmp eax, TLS_EXT_SUPPORTED_VERSIONS
    je .do_vers
    cmp eax, TLS_EXT_KEY_SHARE
    je .do_ks

    ; Unknown extension: forbidden in ServerHello / EncryptedExtensions
    cmp ebx, TLS_HS_CLIENT_HELLO
    je .ext_loop
    jmp .unsupported_ext

.do_sni:
    call _parse_ext_sni
    test rax, rax
    js .ret_err
    jmp .ext_loop

.do_groups:
    call _parse_ext_supported_groups
    test rax, rax
    js .ret_err
    jmp .ext_loop

.do_sigalgs:
    call _parse_ext_sig_algs
    test rax, rax
    js .ret_err
    jmp .ext_loop

.do_alpn:
    call _parse_ext_alpn
    test rax, rax
    js .ret_err
    jmp .ext_loop

.do_vers:
    call _parse_ext_supported_versions
    test rax, rax
    js .ret_err
    jmp .ext_loop

.do_ks:
    call _parse_ext_key_share
    test rax, rax
    js .ret_err
    jmp .ext_loop

.loop_done:
    xor rax, rax
    FN_EPILOGUE 112

.unsupported_ext:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_UNSUPPORTED_EXTENSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 112

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 112

.inval:
    mov rax, AEGIS_ERR_INVAL
.ret_err:
    FN_EPILOGUE 112

; ----------------------------------------------------------------------------
; tls_hs_negotiate_alpn(rdi=ctx*, rsi=view*) -> rax = status
; Purpose:   Negotiates ALPN on the server from ClientHello ext_view against
;            ctx.cfg.alpn_mask and sets ctx.selected_alpn.
; Inputs:    rdi = tls_hs_ctx*, rsi = tls_ext_view*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_PROTOCOL (no_application_protocol).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_negotiate_alpn:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi

    mov dword [r12 + tls_hs_ctx.selected_alpn], TLS_ALPN_NONE

    mov eax, [r13 + tls_ext_view.present_mask]
    test eax, TLS_EXT_BIT_ALPN
    jz .no_client_alpn

    mov eax, [r13 + tls_ext_view.alpn_offer_mask]
    mov ecx, [r12 + tls_hs_ctx.cfg + tls_hs_config.alpn_mask]
    and eax, ecx
    jz .no_overlap

    ; Check preference flag: TLS_CFG_FLAG_PREFER_HTTP11
    mov edx, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test edx, TLS_CFG_FLAG_PREFER_HTTP11
    jnz .prefer_http11

    ; Default: prefer aegis-ws over http/1.1
    test eax, TLS_ALPN_MASK_AEGIS_WS
    jnz .pick_aegisws
    mov dword [r12 + tls_hs_ctx.selected_alpn], TLS_ALPN_HTTP_1_1
    xor rax, rax
    FN_EPILOGUE 0

.prefer_http11:
    test eax, TLS_ALPN_MASK_HTTP_1_1
    jnz .pick_http11
.pick_aegisws:
    mov dword [r12 + tls_hs_ctx.selected_alpn], TLS_ALPN_AEGIS_WS
    xor rax, rax
    FN_EPILOGUE 0

.pick_http11:
    mov dword [r12 + tls_hs_ctx.selected_alpn], TLS_ALPN_HTTP_1_1
    xor rax, rax
    FN_EPILOGUE 0

.no_client_alpn:
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_REQUIRE_ALPN
    jnz .no_overlap
    xor rax, rax
    FN_EPILOGUE 0

.no_overlap:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_NO_APP_PROTOCOL
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_encode_ch_extensions(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
; Purpose:   Serializes ClientHello extensions (without outer u16 length):
;            SNI (if configured), supported_groups (x25519),
;            signature_algorithms (ed25519), ALPN (if alpn_mask != 0),
;            supported_versions (0x0304), key_share (x25519 pubkey).
; Inputs:    rdi = ctx*, rsi = out buffer, rdx = capacity, rcx = out_len*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_OVERFLOW / AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_encode_ch_extensions:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; write cursor
    mov r14, rsi
    add r14, rdx            ; end_ptr = out + cap
    mov r15, rcx            ; out_len*
    mov rbx, rsi            ; base_ptr

    ; 1. Optional SNI extension (0x0000)
    mov rax, [r12 + tls_hs_ctx.cfg + tls_hs_config.sni_name]
    mov r8, [r12 + tls_hs_ctx.cfg + tls_hs_config.sni_len]
    test rax, rax
    jz .skip_sni
    test r8, r8
    jz .skip_sni
    cmp r8, TLS_HS_SNI_MAX_LEN
    ja .inval

    ; Need 9 + sni_len bytes
    lea r9, [r13 + 9]
    add r9, r8
    cmp r9, r14
    ja .overflow

    mov rdi, r13
    mov esi, TLS_EXT_SERVER_NAME
    call tls_write_u16_be
    mov rdi, rax
    lea esi, [r8d + 5]      ; ext_len = list_len(2) + type(1) + len(2) + n
    call tls_write_u16_be
    mov rdi, rax
    lea esi, [r8d + 3]      ; list_len = 3 + n
    call tls_write_u16_be
    mov byte [rax], TLS_SNI_HOST_NAME
    inc rax
    mov rdi, rax
    mov esi, r8d
    call tls_write_u16_be
    mov r13, rax
    mov rdi, r13
    mov rsi, [r12 + tls_hs_ctx.cfg + tls_hs_config.sni_name]
    mov rdx, r8
    add r13, r8
    call aegis_memcpy

.skip_sni:
    ; 2. supported_groups (0x000a): 8 bytes total (00 0a 00 04 00 02 00 1d)
    lea r9, [r13 + 8]
    cmp r9, r14
    ja .overflow
    mov rdi, r13
    mov esi, TLS_EXT_SUPPORTED_GROUPS
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 4
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 2
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_GROUP_X25519
    call tls_write_u16_be
    mov r13, rax

    ; 3. signature_algorithms (0x000d): 8 bytes (00 0d 00 04 00 02 08 07)
    lea r9, [r13 + 8]
    cmp r9, r14
    ja .overflow
    mov rdi, r13
    mov esi, TLS_EXT_SIGNATURE_ALGORITHMS
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 4
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 2
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_SIG_ED25519
    call tls_write_u16_be
    mov r13, rax

    ; 4. Optional ALPN (0x0010)
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.alpn_mask]
    and eax, TLS_ALPN_MASK_BOTH
    jz .skip_alpn

    ; Compute list_len: 9 if aegis-ws, 9 if http/1.1, 18 if both
    xor r8d, r8d
    test eax, TLS_ALPN_MASK_AEGIS_WS
    jz .chk_h11_len
    add r8d, (1 + STR_AEGISWS_LEN)
.chk_h11_len:
    test eax, TLS_ALPN_MASK_HTTP_1_1
    jz .got_alpn_len
    add r8d, (1 + STR_HTTP11_LEN)
.got_alpn_len:
    lea r9, [r13 + 6]
    add r9, r8
    cmp r9, r14
    ja .overflow

    mov rdi, r13
    mov esi, TLS_EXT_ALPN
    call tls_write_u16_be
    mov rdi, rax
    lea esi, [r8d + 2]
    call tls_write_u16_be
    mov rdi, rax
    mov esi, r8d
    call tls_write_u16_be
    mov r13, rax

    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.alpn_mask]
    test eax, TLS_ALPN_MASK_AEGIS_WS
    jz .emit_h11_alpn
    mov byte [r13], STR_AEGISWS_LEN
    inc r13
    mov rdi, r13
    lea rsi, [rel _str_aegisws]
    mov rdx, STR_AEGISWS_LEN
    add r13, STR_AEGISWS_LEN
    call aegis_memcpy
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.alpn_mask]
.emit_h11_alpn:
    test eax, TLS_ALPN_MASK_HTTP_1_1
    jz .skip_alpn
    mov byte [r13], STR_HTTP11_LEN
    inc r13
    mov rdi, r13
    lea rsi, [rel _str_http11]
    mov rdx, STR_HTTP11_LEN
    add r13, STR_HTTP11_LEN
    call aegis_memcpy

.skip_alpn:
    ; 5. supported_versions (0x002b): 7 bytes (00 2b 00 03 02 03 04)
    lea r9, [r13 + 7]
    cmp r9, r14
    ja .overflow
    mov rdi, r13
    mov esi, TLS_EXT_SUPPORTED_VERSIONS
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 3
    call tls_write_u16_be
    mov byte [rax], 2
    inc rax
    mov rdi, rax
    mov esi, TLS_VERSION_1_3
    call tls_write_u16_be
    mov r13, rax

    ; 6. key_share (0x0033): 42 bytes total
    ;    type(2) + ext_len(2=38) + shares_len(2=36) + group(2) + klen(2=32) + key(32)
    lea r9, [r13 + 42]
    cmp r9, r14
    ja .overflow
    mov rdi, r13
    mov esi, TLS_EXT_KEY_SHARE
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 38
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 36
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_GROUP_X25519
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_HS_X25519_KEY_LEN
    call tls_write_u16_be
    mov r13, rax

    mov rdi, r13
    lea rsi, [r12 + tls_hs_ctx.local_x25519_pub]
    mov rdx, TLS_HS_X25519_KEY_LEN
    add r13, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy

    sub r13, rbx
    mov [r15], r13
    xor rax, rax
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_encode_sh_extensions(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
; Purpose:   Serializes ServerHello extensions: supported_versions (0x0304)
;            and key_share (32-byte server X25519 public key). Always 46 bytes.
; Inputs:    rdi = ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_OVERFLOW / AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_encode_sh_extensions:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    cmp rdx, 46
    jb .overflow

    mov r12, rdi
    mov r13, rsi
    mov r15, rcx

    ; 1. supported_versions (6 bytes): 00 2b 00 02 03 04
    mov rdi, r13
    mov esi, TLS_EXT_SUPPORTED_VERSIONS
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 2
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_VERSION_1_3
    call tls_write_u16_be

    ; 2. key_share (40 bytes): 00 33 00 24 00 1d 00 20 + 32B pubkey
    mov rdi, rax
    mov esi, TLS_EXT_KEY_SHARE
    call tls_write_u16_be
    mov rdi, rax
    mov esi, 36
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_GROUP_X25519
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_HS_X25519_KEY_LEN
    call tls_write_u16_be

    mov rdi, rax
    lea rsi, [r12 + tls_hs_ctx.local_x25519_pub]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy

    mov qword [r15], 46
    xor rax, rax
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_encode_ee_extensions(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
; Purpose:   Serializes EncryptedExtensions extensions: empty SNI ack if SNI
;            was received, and selected ALPN if negotiated.
; Inputs:    rdi = ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or AEGIS_ERR_OVERFLOW / AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_encode_ee_extensions:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rsi
    add r14, rdx
    mov r15, rcx
    mov rbx, rsi

    ; Empty SNI ack if client sent SNI
    cmp qword [r12 + tls_hs_ctx.sni_len], 0
    je .check_alpn
    lea r9, [r13 + 4]
    cmp r9, r14
    ja .overflow
    mov rdi, r13
    mov esi, TLS_EXT_SERVER_NAME
    call tls_write_u16_be
    mov rdi, rax
    xor esi, esi
    call tls_write_u16_be
    mov r13, rax

.check_alpn:
    mov eax, [r12 + tls_hs_ctx.selected_alpn]
    cmp eax, TLS_ALPN_NONE
    je .done
    cmp eax, TLS_ALPN_HTTP_1_1
    je .emit_http11
    cmp eax, TLS_ALPN_AEGIS_WS
    je .emit_aegisws
    jmp .done

.emit_http11:
    lea r8, [rel _str_http11]
    mov r9d, STR_HTTP11_LEN
    jmp .emit_alpn_common

.emit_aegisws:
    lea r8, [rel _str_aegisws]
    mov r9d, STR_AEGISWS_LEN

.emit_alpn_common:
    ; 7 + proto_len bytes
    lea r10, [r13 + 7]
    add r10, r9
    cmp r10, r14
    ja .overflow

    mov rdi, r13
    mov esi, TLS_EXT_ALPN
    call tls_write_u16_be
    mov rdi, rax
    lea esi, [r9d + 3]      ; ext_len = list_len(2) + 1 + proto_len
    call tls_write_u16_be
    mov rdi, rax
    lea esi, [r9d + 1]      ; list_len = 1 + proto_len
    call tls_write_u16_be
    mov [rax], r9b
    inc rax
    mov r13, rax

    mov rdi, r13
    mov rsi, r8
    mov rdx, r9
    add r13, r9
    call aegis_memcpy

.done:
    sub r13, rbx
    mov [r15], r13
    xor rax, rax
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
