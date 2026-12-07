; ============================================================================
; src/tls_handshake/hs_auth.asm — Certificate, CertificateVerify & Finished
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Implements RFC 8446 §4.4 authentication messages:
;   - Certificate (type 11): raw 32B Ed25519 key or X.509 DER SPKI extraction
;   - CertificateVerify (type 15): 130-byte context string + Ed25519 sign/verify
;   - Finished (type 20): HKDF-Expand-Label("finished") + HMAC-SHA256 +
;     constant-time verification
;
; Public Symbols:
;   tls_hs_encode_certificate(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
;   tls_hs_decode_certificate(rdi=ctx*, rsi=body, rdx=body_len)
;   tls_hs_encode_cert_verify(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*)
;   tls_hs_decode_cert_verify(rdi=ctx*, rsi=body, rdx=body_len)
;   tls_hs_compute_verify_data(rdi=ctx*, rsi=base_key32, rdx=th32, rcx=out32)
;   tls_hs_encode_finished(rdi=ctx*, rsi=base_key32, rdx=out, rcx=cap, r8=len*)
;   tls_hs_decode_finished(rdi=ctx*, rsi=base_key32, rdx=body, rcx=body_len)
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_memcmp
extern aegis_consttime_eq
extern aegis_zeroize
extern tls_write_u16_be
extern tls_write_u24_be
extern tls_cursor_init
extern tls_cursor_remaining
extern tls_cursor_read_u8
extern tls_cursor_read_u16
extern tls_cursor_read_u24
extern tls_cursor_skip
extern tls_cursor_slice_ptr
extern tls_hs_transcript_hash
extern tls_hs_hkdf_expand_label
extern tls_hs_set_alert

section .rodata

_cv_server_ctx: db "TLS 1.3, server CertificateVerify"
%define CV_CTX_STR_LEN 33

_cv_client_ctx: db "TLS 1.3, client CertificateVerify"

_lbl_finished:  db "finished"
%define LBL_FINISHED_LEN 8

; Ed25519 SubjectPublicKeyInfo prefix in X.509 DER:
;   OID 1.3.101.112 (06 03 2B 65 70) + BIT STRING header (03 21 00)
_ed25519_spki_prefix:
    db 0x06, 0x03, 0x2B, 0x65, 0x70, 0x03, 0x21, 0x00
%define ED25519_SPKI_PREFIX_LEN 8

section .text

global tls_hs_encode_certificate
global tls_hs_decode_certificate
global tls_hs_encode_cert_verify
global tls_hs_decode_cert_verify
global tls_hs_compute_verify_data
global tls_hs_encode_finished
global tls_hs_decode_finished

; ----------------------------------------------------------------------------
; _extract_ed25519_pub(rdi=cert_data, rsi=cert_len, rdx=out32) -> rax = status
; Purpose:   Extracts 32-byte Ed25519 public key from either a raw 32-byte
;            public key or an X.509 DER certificate containing the Ed25519 SPKI
;            OID prefix (06 03 2B 65 70 03 21 00 || pubkey32).
; Inputs:    rdi = cert_data, rsi = cert_len, rdx = out32 buffer.
; Return:    rax = AEGIS_OK or AEGIS_ERR_AUTH.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
_extract_ed25519_pub:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .fail
    test rdx, rdx
    jz .fail

    mov r12, rdi            ; cert_data
    mov r13, rsi            ; cert_len
    mov r14, rdx            ; out32

    cmp r13, TLS_HS_ED25519_KEY_LEN
    jne .scan_der

    mov rdi, r14
    mov rsi, r12
    mov rdx, TLS_HS_ED25519_KEY_LEN
    call aegis_memcpy
    xor rax, rax
    FN_EPILOGUE 0

.scan_der:
    ; Need at least 8 + 32 = 40 bytes
    cmp r13, (ED25519_SPKI_PREFIX_LEN + TLS_HS_ED25519_KEY_LEN)
    jb .fail

    mov r15, r13
    sub r15, (ED25519_SPKI_PREFIX_LEN + TLS_HS_ED25519_KEY_LEN)
    xor rbx, rbx            ; scan offset

.scan_loop:
    cmp rbx, r15
    ja .fail
    lea rdi, [r12 + rbx]
    lea rsi, [rel _ed25519_spki_prefix]
    mov rdx, ED25519_SPKI_PREFIX_LEN
    call aegis_memcmp
    test rax, rax
    jz .found_spki
    inc rbx
    jmp .scan_loop

.found_spki:
    mov rdi, r14
    lea rsi, [r12 + rbx + ED25519_SPKI_PREFIX_LEN]
    mov rdx, TLS_HS_ED25519_KEY_LEN
    call aegis_memcpy
    xor rax, rax
    FN_EPILOGUE 0

.fail:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _build_cv_input(rdi=ctx*, rsi=is_server_signer, rdx=th32, rcx=out130) -> void
; Purpose:   Constructs the 130-byte RFC 8446 §4.4.3 CertificateVerify input:
;            64 * 0x20 || context_string(33) || 0x00 || Transcript-Hash(32).
; Inputs:    rdi = ctx*, esi = 1 if server signed else 0, rdx = th32, rcx = out130.
; Return:    None.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
_build_cv_input:
    FN_PROLOGUE 0
    mov r12d, esi           ; is_server_signer
    mov r13, rdx            ; th32
    mov r14, rcx            ; out130

    ; 64 spaces (0x20)
    mov rdi, r14
    mov esi, 0x20
    mov rdx, 64
    call aegis_memset

    ; 33-byte context string
    lea rdi, [r14 + 64]
    test r12d, r12d
    jz .client_str
    lea rsi, [rel _cv_server_ctx]
    jmp .copy_str
.client_str:
    lea rsi, [rel _cv_client_ctx]
.copy_str:
    mov rdx, CV_CTX_STR_LEN
    call aegis_memcpy

    ; 0x00 separator
    mov byte [r14 + 97], 0

    ; 32-byte Transcript-Hash
    lea rdi, [r14 + 98]
    mov rsi, r13
    mov rdx, TLS_HS_HASH_LEN
    call aegis_memcpy

    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_encode_certificate(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Encodes TLS 1.3 Certificate message with 1 CertificateEntry
;            using cfg.local_cert (if provided) or cfg.local_pubkey (32B).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_encode_certificate:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; out
    mov r14, rdx            ; cap
    mov r15, rcx            ; out_len*

    ; Select cert source: local_cert if present, else 32B local_pubkey
    mov r8, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_cert]
    mov r9, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_cert_len]
    test r8, r8
    jz .use_raw_pub
    test r9, r9
    jnz .have_cert
.use_raw_pub:
    mov r8, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_pubkey]
    test r8, r8
    jz .inval
    mov r9, TLS_HS_ED25519_KEY_LEN

.have_cert:
    ; Total message length:
    ;   hdr(4) + req_ctx_len(1) + cert_list_len(3) + cert_data_len(3) +
    ;   cert_data(r9) + entry_ext_len(2) = 13 + r9
    lea rax, [r9 + 13]
    cmp rax, r14
    ja .overflow

    mov rbx, r8             ; cert_ptr

    ; 4-byte handshake header
    mov byte [r13], TLS_HS_CERTIFICATE
    lea rdi, [r13 + 1]
    lea esi, [r9d + 9]      ; body_len = 9 + r9
    call tls_write_u24_be

    ; certificate_request_context = empty (0x00)
    mov byte [rax], 0
    inc rax

    ; certificate_list_len = 3 + r9 + 2 = 5 + r9
    mov rdi, rax
    lea esi, [r9d + 5]
    call tls_write_u24_be

    ; CertificateEntry.cert_data_len = r9
    mov rdi, rax
    mov esi, r9d
    call tls_write_u24_be

    ; CertificateEntry.cert_data
    mov rdi, rax
    mov rsi, rbx
    mov rdx, r9
    lea r14, [rax + r9]
    call aegis_memcpy

    ; CertificateEntry.extensions_len = 0
    mov rdi, r14
    xor esi, esi
    call tls_write_u16_be

    sub rax, r13
    mov [r15], rax
    xor rax, rax
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_decode_certificate(rdi=ctx*, rsi=body, rdx=body_len) -> rax = status
; Purpose:   Decodes TLS 1.3 Certificate body, extracts leaf Ed25519 pubkey,
;            and checks against cfg.peer_expected_pubkey if configured.
; Inputs:    rdi = tls_hs_ctx*, rsi = body, rdx = body_len.
; Return:    rax = AEGIS_OK or negative error code (sets alert on ctx).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 48.
; ----------------------------------------------------------------------------
tls_hs_decode_certificate:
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

    ; 1. certificate_request_context (must be 0 bytes for server cert)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u8
    test rax, rax
    js .decode_err
    cmp byte [rbp + 24], 0
    jne .illegal_param

    ; 2. certificate_list_len (u24, must equal remaining bytes and > 0)
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u24
    test rax, rax
    js .decode_err
    mov ebx, [rbp + 24]
    test ebx, ebx
    jz .bad_cert

    lea rdi, [rbp]
    call tls_cursor_remaining
    cmp rax, rbx
    jne .decode_err

    ; 3. First CertificateEntry: u24 cert_data_len
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u24
    test rax, rax
    js .decode_err
    mov r15d, [rbp + 24]
    test r15d, r15d
    jz .bad_cert

    lea rdi, [rbp]
    mov rsi, r15
    lea rdx, [rbp + 32]     ; cert_data_ptr
    call tls_cursor_slice_ptr
    test rax, rax
    js .decode_err

    ; Extract Ed25519 pubkey into ctx.peer_ed25519_pub
    mov rdi, [rbp + 32]
    mov rsi, r15
    lea rdx, [r12 + tls_hs_ctx.peer_ed25519_pub]
    call _extract_ed25519_pub
    test rax, rax
    js .bad_cert

    ; Read & skip entry extensions
    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx esi, word [rbp + 24]
    lea rdi, [rbp]
    call tls_cursor_skip
    test rax, rax
    js .decode_err

    ; Skip any additional chain entries with strict bounds validation
.chain_loop:
    lea rdi, [rbp]
    call tls_cursor_remaining
    test rax, rax
    jz .verify_pinned

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u24
    test rax, rax
    js .decode_err
    mov esi, [rbp + 24]
    lea rdi, [rbp]
    call tls_cursor_skip
    test rax, rax
    js .decode_err

    lea rdi, [rbp]
    lea rsi, [rbp + 24]
    call tls_cursor_read_u16
    test rax, rax
    js .decode_err
    movzx esi, word [rbp + 24]
    lea rdi, [rbp]
    call tls_cursor_skip
    test rax, rax
    js .decode_err
    jmp .chain_loop

.verify_pinned:
    mov rsi, [r12 + tls_hs_ctx.cfg + tls_hs_config.peer_expected_pubkey]
    test rsi, rsi
    jz .ok
    lea rdi, [r12 + tls_hs_ctx.peer_ed25519_pub]
    mov rdx, TLS_HS_ED25519_KEY_LEN
    call aegis_consttime_eq
    cmp rax, 1
    jne .bad_cert

.ok:
    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_PEER_CERT_PUB_OK
    xor rax, rax
    FN_EPILOGUE 48

.bad_cert:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_BAD_CERTIFICATE
    mov rcx, AEGIS_ERR_AUTH
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_AUTH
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
    FN_EPILOGUE 48

; ----------------------------------------------------------------------------
; tls_hs_encode_cert_verify(rdi=ctx*, rsi=out, rdx=cap, rcx=out_len*) -> rax
; Purpose:   Signs Transcript-Hash(CH..Certificate) with Ed25519 and encodes
;            CertificateVerify (4B header + u16 0x0807 + u16 64 + 64B sig).
; Inputs:    rdi = tls_hs_ctx*, rsi = out, rdx = cap, rcx = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 176 (th32 + cv_input[130] + alignment).
; ----------------------------------------------------------------------------
tls_hs_encode_cert_verify:
    FN_PROLOGUE 176
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    cmp rdx, (TLS_HS_HDR_LEN + 4 + TLS_HS_ED25519_SIG_LEN)
    jb .overflow

    mov r12, rdi
    mov r13, rsi
    mov r14, rcx            ; out_len*

    mov rax, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_privkey]
    test rax, rax
    jz .inval
    mov rax, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_pubkey]
    test rax, rax
    jz .inval

    ; Compute Transcript-Hash into [rbp + 0..31]
    mov rdi, r12
    lea rsi, [rbp]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Build 130-byte CV input at [rbp + 32..161]
    xor esi, esi
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_SERVER
    sete sil
    mov rdi, r12
    lea rdx, [rbp]
    lea rcx, [rbp + 32]
    call _build_cv_input

    ; Write header + algorithm + sig_len
    mov byte [r13], TLS_HS_CERTIFICATE_VERIFY
    lea rdi, [r13 + 1]
    mov esi, (4 + TLS_HS_ED25519_SIG_LEN)
    call tls_write_u24_be
    mov rdi, rax
    mov esi, TLS_SIG_ED25519
    call tls_write_u16_be
    mov rdi, rax
    mov esi, TLS_HS_ED25519_SIG_LEN
    call tls_write_u16_be
    mov rbx, rax            ; sig64_out

    ; Call kex_vt.ed25519_sign(sig64_out, cv_input, 130, sk32, pk32)
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.kex_vt]
    mov rdi, rbx
    lea rsi, [rbp + 32]
    mov rdx, TLS_HS_CV_INPUT_LEN
    mov rcx, [r12 + tls_hs_ctx.cfg + tls_hs_config.local_privkey]
    mov r8,  [r12 + tls_hs_ctx.cfg + tls_hs_config.local_pubkey]
    call [r15 + aegis_kex_vtable.ed25519_sign]
    mov rbx, rax

    ; Zeroize stack transcript & CV input
    mov rdi, rbp
    mov rsi, 176
    call aegis_zeroize

    test rbx, rbx
    js .sign_err

    mov qword [r14], (TLS_HS_HDR_LEN + 4 + TLS_HS_ED25519_SIG_LEN)
    xor rax, rax
    FN_EPILOGUE 176

.sign_err:
    mov rax, rbx
    FN_EPILOGUE 176
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 176
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 176

; ----------------------------------------------------------------------------
; tls_hs_decode_cert_verify(rdi=ctx*, rsi=body, rdx=body_len) -> rax = status
; Purpose:   Verifies CertificateVerify Ed25519 signature over the current
;            transcript hash (CH..Certificate) using ctx.peer_ed25519_pub.
; Inputs:    rdi = tls_hs_ctx*, rsi = body, rdx = body_len.
; Return:    rax = AEGIS_OK or negative error code (sets alert on ctx).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 176.
; ----------------------------------------------------------------------------
tls_hs_decode_cert_verify:
    FN_PROLOGUE 176
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    test dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_PEER_CERT_PUB_OK
    jz .bad_state

    ; Exact length: u16 alg(2) + u16 sig_len(2) + 64B sig = 68 bytes
    cmp r14, (4 + TLS_HS_ED25519_SIG_LEN)
    jne .decode_err

    movzx eax, word [r13]
    xchg al, ah
    cmp eax, TLS_SIG_ED25519
    jne .illegal_param

    movzx eax, word [r13 + 2]
    xchg al, ah
    cmp eax, TLS_HS_ED25519_SIG_LEN
    jne .decode_err

    lea rbx, [r13 + 4]      ; sig64

    ; Compute Transcript-Hash into [rbp + 0..31]
    mov rdi, r12
    lea rsi, [rbp]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Peer is server if our role is client
    xor esi, esi
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_CLIENT
    sete sil
    mov rdi, r12
    lea rdx, [rbp]
    lea rcx, [rbp + 32]
    call _build_cv_input

    ; Call kex_vt.ed25519_verify(sig64, cv_input, 130, peer_ed25519_pub)
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.kex_vt]
    mov rdi, rbx
    lea rsi, [rbp + 32]
    mov rdx, TLS_HS_CV_INPUT_LEN
    lea rcx, [r12 + tls_hs_ctx.peer_ed25519_pub]
    call [r15 + aegis_kex_vtable.ed25519_verify]
    mov rbx, rax

    mov rdi, rbp
    mov rsi, 176
    call aegis_zeroize

    test rbx, rbx
    js .decrypt_err
    jnz .decrypt_err

    xor rax, rax
    FN_EPILOGUE 176

.decrypt_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECRYPT_ERROR
    mov rcx, AEGIS_ERR_AUTH
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 176

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 176

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 176

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 176
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 176

; ----------------------------------------------------------------------------
; tls_hs_compute_verify_data(rdi=ctx*, rsi=base_key32, rdx=th32, rcx=out32)
; Purpose:   Computes RFC 8446 §4.4.4 Finished verify_data:
;              finished_key = HKDF-Expand-Label(base_key, "finished", "", 32)
;              verify_data  = HMAC-SHA256(finished_key, th32)
; Inputs:    rdi = tls_hs_ctx*, rsi = base_key32, rdx = th32, rcx = out32.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32 (finished_key[32]).
; ----------------------------------------------------------------------------
tls_hs_compute_verify_data:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rdx            ; th32
    mov r14, rcx            ; out32
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]

    ; finished_key = HKDF-Expand-Label(base_key32, "finished", 8, "", 0, fkey, 32)
    mov rdi, r12
    ; rsi = base_key32
    lea rdx, [rel _lbl_finished]
    mov rcx, LBL_FINISHED_LEN
    xor r8, r8              ; ctx = NULL
    xor r9, r9              ; clen = 0
    sub rsp, 8
    push qword TLS_HS_HASH_LEN
    lea rax, [rbp]          ; out = finished_key
    push rax
    ; Use tls_hs_hkdf_expand_label(ctx, secret, lbl, llen, th, th_len, out, olen)
    ; Wait: direct vtable call is simpler here:
    add rsp, 24

    mov rdi, rsi            ; secret
    lea rsi, [rel _lbl_finished]
    mov rdx, LBL_FINISHED_LEN
    xor ecx, ecx            ; context = NULL
    xor r8d, r8d            ; ctx_len = 0
    lea r9, [rbp]           ; out = finished_key
    sub rsp, 8
    push qword TLS_HS_HASH_LEN
    call [r15 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    test rax, rax
    js .wipe_err

    ; verify_data = HMAC-SHA256(finished_key, 32, th32, 32, out32)
    lea rdi, [rbp]
    mov rsi, TLS_HS_HASH_LEN
    mov rdx, r13
    mov rcx, TLS_HS_HASH_LEN
    mov r8, r14
    call [r15 + aegis_hash_vtable.hmac_sha256]
    mov rbx, rax

    mov rdi, rbp
    mov rsi, TLS_HS_HASH_LEN
    call aegis_zeroize

    mov rax, rbx
    FN_EPILOGUE 32

.wipe_err:
    mov rbx, rax
    mov rdi, rbp
    mov rsi, TLS_HS_HASH_LEN
    call aegis_zeroize
    mov rax, rbx
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_encode_finished(rdi=ctx*, rsi=base_key32, rdx=out, rcx=cap, r8=len*)
; Purpose:   Encodes Finished handshake message (4B header + 32B verify_data).
; Inputs:    rdi = ctx*, rsi = base_key32, rdx = out, rcx = cap, r8 = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32 (th32).
; ----------------------------------------------------------------------------
tls_hs_encode_finished:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    test r8, r8
    jz .inval
    cmp rcx, (TLS_HS_HDR_LEN + TLS_HS_HASH_LEN)
    jb .overflow

    mov r12, rdi
    mov r13, rsi            ; base_key32
    mov r14, rdx            ; out
    mov r15, r8             ; out_len*

    ; Compute current Transcript-Hash
    mov rdi, r12
    lea rsi, [rbp]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Write 4-byte header
    mov byte [r14], TLS_HS_FINISHED
    lea rdi, [r14 + 1]
    mov esi, TLS_HS_HASH_LEN
    call tls_write_u24_be

    ; Compute verify_data directly into out + 4
    mov rdi, r12
    mov rsi, r13
    lea rdx, [rbp]
    lea rcx, [r14 + TLS_HS_HDR_LEN]
    call tls_hs_compute_verify_data
    test rax, rax
    js .err_out

    mov qword [r15], (TLS_HS_HDR_LEN + TLS_HS_HASH_LEN)
    xor rax, rax
    FN_EPILOGUE 32

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 32
.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_decode_finished(rdi=ctx*, rsi=base_key32, rdx=body, rcx=body_len)
; Purpose:   Verifies received Finished message in constant time against the
;            expected verify_data computed from Transcript-Hash before Finished.
; Inputs:    rdi = ctx*, rsi = base_key32, rdx = body, rcx = body_len.
; Return:    rax = AEGIS_OK or AEGIS_ERR_BAD_MAC / AEGIS_ERR_PROTOCOL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 64 (th32 + expected_vd[32]).
; ----------------------------------------------------------------------------
tls_hs_decode_finished:
    FN_PROLOGUE 64
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi
    mov r13, rsi            ; base_key32
    mov r14, rdx            ; recv_vd

    cmp rcx, TLS_HS_HASH_LEN
    jne .decode_err

    ; Compute Transcript-Hash into [rbp + 0..31]
    mov rdi, r12
    lea rsi, [rbp]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; Compute expected_vd into [rbp + 32..63]
    mov rdi, r12
    mov rsi, r13
    lea rdx, [rbp]
    lea rcx, [rbp + 32]
    call tls_hs_compute_verify_data
    test rax, rax
    js .wipe_err

    ; Constant-time comparison
    mov rdi, r14
    lea rsi, [rbp + 32]
    mov rdx, TLS_HS_HASH_LEN
    call aegis_consttime_eq
    mov rbx, rax

    mov rdi, rbp
    mov rsi, 64
    call aegis_zeroize

    cmp rbx, 1
    jne .bad_mac

    xor rax, rax
    FN_EPILOGUE 64

.bad_mac:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECRYPT_ERROR
    mov rcx, AEGIS_ERR_BAD_MAC
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_BAD_MAC
    FN_EPILOGUE 64

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 64

.wipe_err:
    mov rbx, rax
    mov rdi, rbp
    mov rsi, 64
    call aegis_zeroize
    mov rax, rbx
    FN_EPILOGUE 64

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 64
