; ============================================================================
; src/tls_handshake/hs_messages.asm — ClientHello, ServerHello & EE Codecs
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Implements RFC 8446 §4.1.2 (ClientHello), §4.1.3 (ServerHello), and
; §4.3.1 (EncryptedExtensions) serialization and validation.
;
; Public Symbols:
;   tls_hs_encode_client_hello(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
;   tls_hs_decode_client_hello(rdi=ctx*, rsi=body, rdx=body_len)
;   tls_hs_encode_server_hello(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
;   tls_hs_decode_server_hello(rdi=ctx*, rsi=body, rdx=body_len)
;   tls_hs_encode_encrypted_extensions(rdi=ctx*, rsi=out, rdx=cap, rcx=len*)
;   tls_hs_decode_encrypted_extensions(rdi=ctx*, rsi=body, rdx=body_len)
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memcmp
extern aegis_consttime_eq
extern tls_write_u16_be
extern tls_write_u24_be
extern tls_cursor_init
extern tls_cursor_remaining
extern tls_cursor_read_u8
extern tls_cursor_read_u16
extern tls_cursor_read_bytes
extern tls_cursor_slice_ptr
extern tls_hs_parse_extensions
extern tls_hs_negotiate_alpn
extern tls_hs_encode_ch_extensions
extern tls_hs_encode_sh_extensions
extern tls_hs_encode_ee_extensions
extern tls_hs_set_alert

section .rodata

; RFC 8446 §4.1.3 HelloRetryRequest special random sentinel (32 bytes)
_hrr_random_magic:
    db 0xCF, 0x21, 0xAD, 0x74, 0xE5, 0x9A, 0x61, 0x11
    db 0xBE, 0x1D, 0x8C, 0x02, 0x1E, 0x65, 0xB8, 0x91
    db 0xC2, 0xA2, 0x11, 0x16, 0x7A, 0xBB, 0x8C, 0x5E
    db 0x07, 0x9E, 0x09, 0xE2, 0xC8, 0xA8, 0x33, 0x9C

section .text

global tls_hs_encode_client_hello
global tls_hs_decode_client_hello
global tls_hs_encode_server_hello
global tls_hs_decode_server_hello
global tls_hs_encode_encrypted_extensions
global tls_hs_decode_encrypted_extensions

; ----------------------------------------------------------------------------
; tls_hs_encode_client_hello(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Encodes a complete TLS 1.3 ClientHello handshake message (with
;            4-byte handshake header) into out[0..cap).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16.
; ----------------------------------------------------------------------------
tls_hs_encode_client_hello:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; base_out
    mov r14, rsi
    add r14, rdx            ; end_out
    mov r15, rcx            ; out_len*

    ; Fixed minimum before extensions:
    ;   hdr(4) + legacy_ver(2) + random(32) + sid_len(1) + sid(<=32) +
    ;   cs_len(2) + cs(4) + comp_len(1) + comp(1) + ext_len(2)
    mov r8, [r12 + tls_hs_ctx.legacy_session_id_len]
    cmp r8, TLS_HS_SESSION_ID_MAX
    ja .inval
    lea rax, [r13 + 49]
    add rax, r8
    cmp rax, r14
    ja .overflow

    ; Reserve 4-byte handshake header (filled at the end)
    lea rbx, [r13 + TLS_HS_HDR_LEN]

    ; legacy_version = 0x0303
    mov rdi, rbx
    mov esi, TLS_VERSION_1_2
    call tls_write_u16_be
    mov rbx, rax

    ; 32-byte client_random
    mov rdi, rbx
    lea rsi, [r12 + tls_hs_ctx.client_random]
    mov rdx, TLS_HS_RANDOM_LEN
    add rbx, TLS_HS_RANDOM_LEN
    call aegis_memcpy

    ; legacy_session_id
    mov r8, [r12 + tls_hs_ctx.legacy_session_id_len]
    mov [rbx], r8b
    inc rbx
    test r8, r8
    jz .no_sid
    mov rdi, rbx
    lea rsi, [r12 + tls_hs_ctx.legacy_session_id]
    mov rdx, r8
    add rbx, r8
    call aegis_memcpy

.no_sid:
    ; cipher_suites: offer both 0x1303 and 0x1301 in preference order
    mov rdi, rbx
    mov esi, 4              ; 2 cipher suites * 2 bytes
    call tls_write_u16_be
    mov rbx, rax

    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.cipher_pref]
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .prefer_aes
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_PREFER_AES_GCM
    jnz .prefer_aes

    ; Default: ChaCha20-Poly1305 first, then AES-128-GCM
    mov rdi, rbx
    mov esi, TLS_CS_CHACHA20_POLY1305_SHA256
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_CS_AES_128_GCM_SHA256
    call tls_write_u16_be
    mov rbx, rax
    jmp .comp_methods

.prefer_aes:
    mov rdi, rbx
    mov esi, TLS_CS_AES_128_GCM_SHA256
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_CS_CHACHA20_POLY1305_SHA256
    call tls_write_u16_be
    mov rbx, rax

.comp_methods:
    ; legacy_compression_methods: { 0x01, 0x00 }
    mov byte [rbx], 1
    mov byte [rbx + 1], 0
    add rbx, 2

    ; Reserve 2 bytes for extensions length, encode extensions after it
    mov r8, rbx             ; ext_len_ptr
    add rbx, 2
    mov rdx, r14
    sub rdx, rbx            ; remaining cap
    jb .overflow

    mov [rbp], r8           ; save ext_len_ptr across call
    mov rdi, r12
    mov rsi, rbx
    ; rdx already remaining cap
    lea rcx, [rbp + 8]      ; ext_written_len
    call tls_hs_encode_ch_extensions
    test rax, rax
    js .err_out

    mov r8, [rbp]
    mov rsi, [rbp + 8]      ; ext_written_len
    mov rdi, r8
    ; esi = ext_written_len
    call tls_write_u16_be

    add rbx, [rbp + 8]      ; end of message

    ; Fill 4-byte handshake header
    mov rax, rbx
    sub rax, r13
    sub rax, TLS_HS_HDR_LEN ; body_len
    mov byte [r13], TLS_HS_CLIENT_HELLO
    lea rdi, [r13 + 1]
    mov esi, eax
    call tls_write_u24_be

    mov rax, rbx
    sub rax, r13
    mov [r15], rax
    xor rax, rax
    FN_EPILOGUE 16

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_hs_decode_client_hello(rdi=ctx*, rsi=body, rdx=body_len) -> rax = status
; Purpose:   Decodes and validates ClientHello body, selects cipher suite,
;            parses extensions, validates X25519 + Ed25519 + TLS 1.3 + SNI/ALPN.
; Inputs:    rdi = tls_hs_ctx*, rsi = ClientHello body, rdx = body_len.
; Return:    rax = AEGIS_OK or negative error code (sets alert on ctx).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48 (cursor + scratch).
; ----------------------------------------------------------------------------
tls_hs_decode_client_hello:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; body
    mov r14, rdx            ; body_len

    lea rdi, [rbp]
    mov rsi, r13
    mov rdx, r14
    call tls_cursor_init
    test rax, rax
    js .decode_err

    ; 1. legacy_version (must be 0x0303)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_VERSION_1_2
    jne .proto_ver

    ; 2. 32-byte client_random
    lea rdi, [rbp]
    lea rsi, [r12 + tls_hs_ctx.client_random]
    mov rdx, TLS_HS_RANDOM_LEN
    call tls_cursor_read_bytes
    test rax, rax
    js .decode_err

    ; 3. legacy_session_id (u8 len <= 32)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx r15d, byte [rbp + 24]
    cmp r15d, TLS_HS_SESSION_ID_MAX
    ja .decode_err
    mov [r12 + tls_hs_ctx.legacy_session_id_len], r15
    test r15d, r15d
    jz .read_ciphers
    lea rdi, [rbp]
    lea rsi, [r12 + tls_hs_ctx.legacy_session_id]
    mov rdx, r15
    call tls_cursor_read_bytes
    test rax, rax
    js .decode_err

.read_ciphers:
    ; 4. cipher_suites (u16 len, even >= 2)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24]
    test r15d, r15d
    jz .decode_err
    test r15d, 1
    jnz .decode_err

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]     ; cipher_suites_ptr
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    ; Scan offered cipher suites for 0x1303 (bit 0) and 0x1301 (bit 1)
    mov rsi, [rbp + 32]
    xor ebx, ebx            ; offered mask
    xor r8d, r8d            ; offset
.cs_loop:
    cmp r8d, r15d
    jae .cs_done
    movzx eax, word [rsi + r8]
    xchg al, ah
    cmp eax, TLS_CS_CHACHA20_POLY1305_SHA256
    je .cs_has_chacha
    cmp eax, TLS_CS_AES_128_GCM_SHA256
    je .cs_has_aes
    jmp .cs_next
.cs_has_chacha:
    or ebx, 1
    jmp .cs_next
.cs_has_aes:
    or ebx, 2
.cs_next:
    add r8d, 2
    jmp .cs_loop

.cs_done:
    test ebx, ebx
    jz .hs_failure

    ; Select cipher per server preference
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.cipher_pref]
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .srv_pref_aes
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .srv_pref_chacha
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_PREFER_AES_GCM
    jnz .srv_pref_aes

.srv_pref_chacha:
    test ebx, 1
    jnz .pick_chacha
    mov dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_AES_128_GCM
    jmp .read_comp

.srv_pref_aes:
    test ebx, 2
    jnz .pick_aes
.pick_chacha:
    mov dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_CHACHA20_POLY1305
    jmp .read_comp
.pick_aes:
    mov dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_AES_128_GCM

.read_comp:
    ; 5. legacy_compression_methods: must be length 1 and value 0x00
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx eax, byte [rbp + 24]
    cmp eax, 1
    jne .illegal_param

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx eax, byte [rbp + 24]
    test eax, eax
    jnz .illegal_param

    ; 6. extensions (u16 len, must consume exact remainder of body)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24]

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, r15
    jne .decode_err

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    mov rdi, r12
    mov rsi, [rbp + 32]
    mov rdx, r15
    mov ecx, TLS_HS_CLIENT_HELLO
    lea r8, [r12 + tls_hs_ctx.ext_view]
    call tls_hs_parse_extensions
    test rax, rax
    js .err_out

    ; Validate mandatory TLS 1.3 extensions
    lea rbx, [r12 + tls_hs_ctx.ext_view]
    cmp dword [rbx + tls_ext_view.supported_versions_ok], 1
    jne .proto_ver
    cmp dword [rbx + tls_ext_view.has_x25519], 1
    jne .missing_ext
    cmp dword [rbx + tls_ext_view.has_ed25519], 1
    jne .missing_ext
    cmp dword [rbx + tls_ext_view.has_key_share], 1
    jne .missing_ext

    ; Copy peer X25519 public key into ctx.peer_x25519_pub
    lea rdi, [r12 + tls_hs_ctx.peer_x25519_pub]
    lea rsi, [rbx + tls_ext_view.key_share_pub]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy

    ; Copy SNI if present; check REQUIRE_SNI flag
    mov r8, [rbx + tls_ext_view.sni_len]
    mov [r12 + tls_hs_ctx.sni_len], r8
    test r8, r8
    jz .chk_req_sni
    lea rdi, [r12 + tls_hs_ctx.sni_buf]
    mov rsi, [rbx + tls_ext_view.sni_ptr]
    mov rdx, r8
    call aegis_memcpy
    jmp .do_alpn

.chk_req_sni:
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_REQUIRE_SNI
    jnz .missing_ext

.do_alpn:
    mov rdi, r12
    mov rsi, rbx
    call tls_hs_negotiate_alpn
    test rax, rax
    js .err_out

    xor rax, rax
    FN_EPILOGUE 48

.missing_ext:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_MISSING_EXTENSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 48

.hs_failure:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_HANDSHAKE_FAILURE
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 48

.proto_ver:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_PROTOCOL_VERSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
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

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; tls_hs_encode_server_hello(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Encodes TLS 1.3 ServerHello (with 4-byte handshake header).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16.
; ----------------------------------------------------------------------------
tls_hs_encode_server_hello:
    FN_PROLOGUE 16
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

    mov r8, [r12 + tls_hs_ctx.legacy_session_id_len]
    cmp r8, TLS_HS_SESSION_ID_MAX
    ja .inval
    ; hdr(4) + ver(2) + rand(32) + sid_len(1) + sid(r8) + cs(2) + comp(1) + ext_len(2) + ext(46) = 90 + r8
    lea rax, [r13 + 90]
    add rax, r8
    cmp rax, r14
    ja .overflow

    lea rbx, [r13 + TLS_HS_HDR_LEN]

    ; legacy_version = 0x0303
    mov rdi, rbx
    mov esi, TLS_VERSION_1_2
    call tls_write_u16_be
    mov rbx, rax

    ; 32-byte server_random
    mov rdi, rbx
    lea rsi, [r12 + tls_hs_ctx.server_random]
    mov rdx, TLS_HS_RANDOM_LEN
    add rbx, TLS_HS_RANDOM_LEN
    call aegis_memcpy

    ; legacy_session_id_echo
    mov r8, [r12 + tls_hs_ctx.legacy_session_id_len]
    mov [rbx], r8b
    inc rbx
    test r8, r8
    jz .no_sid
    mov rdi, rbx
    lea rsi, [r12 + tls_hs_ctx.legacy_session_id]
    mov rdx, r8
    add rbx, r8
    call aegis_memcpy

.no_sid:
    ; selected cipher_suite
    mov esi, TLS_CS_AES_128_GCM_SHA256
    cmp dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_AES_128_GCM
    je .write_cs
    mov esi, TLS_CS_CHACHA20_POLY1305_SHA256
.write_cs:
    mov rdi, rbx
    call tls_write_u16_be
    mov rbx, rax

    ; legacy_compression_method = 0
    mov byte [rbx], 0
    inc rbx

    ; extensions length + extensions
    mov [rbp], rbx
    add rbx, 2
    mov rdx, r14
    sub rdx, rbx
    mov rdi, r12
    mov rsi, rbx
    lea rcx, [rbp + 8]
    call tls_hs_encode_sh_extensions
    test rax, rax
    js .err_out

    mov rdi, [rbp]
    mov rsi, [rbp + 8]
    call tls_write_u16_be
    add rbx, [rbp + 8]

    ; 4-byte handshake header
    mov rax, rbx
    sub rax, r13
    sub rax, TLS_HS_HDR_LEN
    mov byte [r13], TLS_HS_SERVER_HELLO
    lea rdi, [r13 + 1]
    mov esi, eax
    call tls_write_u24_be

    mov rax, rbx
    sub rax, r13
    mov [r15], rax
    xor rax, rax
    FN_EPILOGUE 16

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_hs_decode_server_hello(rdi=ctx*, rsi=body, rdx=body_len) -> rax = status
; Purpose:   Decodes and validates ServerHello body on the client side.
; Inputs:    rdi = tls_hs_ctx*, rsi = ServerHello body, rdx = body_len.
; Return:    rax = AEGIS_OK or negative error code (sets alert on ctx).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48.
; ----------------------------------------------------------------------------
tls_hs_decode_server_hello:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    lea rdi, [rbp]
    mov rsi, r13
    mov rdx, r14
    call tls_cursor_init
    test rax, rax
    js .decode_err

    ; 1. legacy_version == 0x0303
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_VERSION_1_2
    jne .proto_ver

    ; 2. 32-byte server_random (reject HelloRetryRequest sentinel)
    lea rdi, [rbp]
    lea rsi, [r12 + tls_hs_ctx.server_random]
    mov rdx, TLS_HS_RANDOM_LEN
    call tls_cursor_read_bytes
    test rax, rax
    js .decode_err

    lea rdi, [r12 + tls_hs_ctx.server_random]
    lea rsi, [rel _hrr_random_magic]
    mov rdx, TLS_HS_RANDOM_LEN
    call aegis_consttime_eq
    cmp rax, 1
    je .illegal_param

    ; 3. legacy_session_id_echo must match ctx.legacy_session_id
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    movzx r15d, byte [rbp + 24]
    cmp r15, [r12 + tls_hs_ctx.legacy_session_id_len]
    jne .illegal_param
    test r15, r15
    jz .read_cs
    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err
    mov rdi, [rbp + 32]
    lea rsi, [r12 + tls_hs_ctx.legacy_session_id]
    mov rdx, r15
    call aegis_memcmp
    test rax, rax
    jnz .illegal_param

.read_cs:
    ; 4. cipher_suite
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx eax, word [rbp + 24]
    cmp eax, TLS_CS_CHACHA20_POLY1305_SHA256
    je .cs_chacha
    cmp eax, TLS_CS_AES_128_GCM_SHA256
    je .cs_aes
    jmp .illegal_param

.cs_chacha:
    mov dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_CHACHA20_POLY1305
    jmp .read_comp
.cs_aes:
    mov dword [r12 + tls_hs_ctx.selected_cipher], AEGIS_CIPHER_AES_128_GCM

.read_comp:
    ; 5. legacy_compression_method == 0
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    cmp byte [rbp + 24], 0
    jne .illegal_param

    ; 6. extensions
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24]

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, r15
    jne .decode_err

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    mov rdi, r12
    mov rsi, [rbp + 32]
    mov rdx, r15
    mov ecx, TLS_HS_SERVER_HELLO
    lea r8, [r12 + tls_hs_ctx.ext_view]
    call tls_hs_parse_extensions
    test rax, rax
    js .err_out

    lea rbx, [r12 + tls_hs_ctx.ext_view]
    cmp dword [rbx + tls_ext_view.supported_versions_ok], 1
    jne .proto_ver
    cmp dword [rbx + tls_ext_view.has_key_share], 1
    jne .missing_ext

    lea rdi, [r12 + tls_hs_ctx.peer_x25519_pub]
    lea rsi, [rbx + tls_ext_view.key_share_pub]
    mov rdx, TLS_HS_X25519_KEY_LEN
    call aegis_memcpy

    xor rax, rax
    FN_EPILOGUE 48

.missing_ext:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_MISSING_EXTENSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 48

.proto_ver:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_PROTOCOL_VERSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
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

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; tls_hs_encode_encrypted_extensions(rdi=ctx*, rsi=out, rdx=cap, rcx=len*)
; Purpose:   Encodes EncryptedExtensions handshake message (4B header + u16
;            extensions list).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 16.
; ----------------------------------------------------------------------------
tls_hs_encode_encrypted_extensions:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    cmp rdx, 6
    jb .overflow

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx

    lea rbx, [r13 + TLS_HS_HDR_LEN + 2]
    mov rdx, r14
    sub rdx, 6
    mov rdi, r12
    mov rsi, rbx
    lea rcx, [rbp]
    call tls_hs_encode_ee_extensions
    test rax, rax
    js .err_out

    mov r8, [rbp]           ; ext_len
    lea rdi, [r13 + TLS_HS_HDR_LEN]
    mov esi, r8d
    call tls_write_u16_be

    mov byte [r13], TLS_HS_ENCRYPTED_EXTENSIONS
    lea rdi, [r13 + 1]
    lea esi, [r8d + 2]
    call tls_write_u24_be

    lea rax, [r8 + TLS_HS_HDR_LEN + 2]
    mov [r15], rax
    xor rax, rax
    FN_EPILOGUE 16

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_hs_decode_encrypted_extensions(rdi=ctx*, rsi=body, rdx=body_len) -> rax
; Purpose:   Decodes EncryptedExtensions body and validates selected ALPN.
; Inputs:    rdi = tls_hs_ctx*, rsi = body, rdx = body_len.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48.
; ----------------------------------------------------------------------------
tls_hs_decode_encrypted_extensions:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    lea rdi, [rbp]
    mov rsi, r13
    mov rdx, r14
    call tls_cursor_init
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx r15d, word [rbp + 24]

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, r15
    jne .decode_err

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    mov rdi, r12
    mov rsi, [rbp + 32]
    mov rdx, r15
    mov ecx, TLS_HS_ENCRYPTED_EXTENSIONS
    lea r8, [r12 + tls_hs_ctx.ext_view]
    call tls_hs_parse_extensions
    test rax, rax
    js .err_out

    ; Record negotiated ALPN if server sent ALPN
    lea rbx, [r12 + tls_hs_ctx.ext_view]
    mov eax, [rbx + tls_ext_view.present_mask]
    test eax, TLS_EXT_BIT_ALPN
    jz .no_alpn

    mov eax, [rbx + tls_ext_view.alpn_selected]
    cmp eax, TLS_ALPN_NONE
    je .illegal_param

    ; Verify server selection was in client's offered alpn_mask
    mov ecx, [r12 + tls_hs_ctx.cfg + tls_hs_config.alpn_mask]
    cmp eax, TLS_ALPN_HTTP_1_1
    jne .chk_aws_mask
    test ecx, TLS_ALPN_MASK_HTTP_1_1
    jz .illegal_param
    jmp .store_alpn
.chk_aws_mask:
    test ecx, TLS_ALPN_MASK_AEGIS_WS
    jz .illegal_param
.store_alpn:
    mov [r12 + tls_hs_ctx.selected_alpn], eax
    xor rax, rax
    FN_EPILOGUE 48

.no_alpn:
    mov dword [r12 + tls_hs_ctx.selected_alpn], TLS_ALPN_NONE
    mov eax, [r12 + tls_hs_ctx.cfg + tls_hs_config.flags]
    test eax, TLS_CFG_FLAG_REQUIRE_ALPN
    jnz .missing_ext
    xor rax, rax
    FN_EPILOGUE 48

.missing_ext:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_MISSING_EXTENSION
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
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

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 48
