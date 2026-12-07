; ============================================================================
; src/tls_handshake/hs_keysched.asm — RFC 8446 §7.1 Key Schedule & KeyUpdate
; ============================================================================
; Module: tls_handshake (Worker w5)
; Architecture: x86-64 + SSE2, dual-ABI (Win64 / ELF64 via core/abi.inc)
;
; Implements the full TLS 1.3 key schedule:
;   early_secret -> derived -> handshake_secret (c_hs_traffic, s_hs_traffic)
;   -> derived -> master_secret (c_ap_traffic, s_ap_traffic, exp_master)
;   -> resumption_master -> KeyUpdate ("traffic upd") bidirectional rotation.
;
; Public Symbols:
;   tls_hs_transcript_append(rdi=ctx*, rsi=data, rdx=len) -> rax = status
;   tls_hs_transcript_hash(rdi=ctx*, rsi=out32) -> rax = status
;   tls_hs_hkdf_expand_label(rdi=ctx*, rsi=sec, rdx=lbl, rcx=llen, r8=c,
;                            r9=clen, [rsp+8]=out, [rsp+16]=olen) -> rax
;   tls_hs_derive_secret(rdi=ctx*, rsi=sec, rdx=lbl, rcx=llen, r8=th32,
;                        r9=out32) -> rax = status
;   tls_hs_derive_traffic_keys(rdi=ctx*, rsi=secret32, rdx=key_mat*) -> rax
;   tls_hs_ks_init_early(rdi=ctx*) -> rax = status
;   tls_hs_ks_derive_handshake(rdi=ctx*) -> rax = status
;   tls_hs_ks_derive_application(rdi=ctx*) -> rax = status
;   tls_hs_ks_derive_resumption(rdi=ctx*) -> rax = status
;   tls_hs_key_update_step(rdi=ctx*, esi=is_write_side) -> rax = status
;   tls_hs_encode_key_update(rdi=ctx*, esi=req, rdx=out, rcx=cap, r8=len*)
;   tls_hs_process_key_update(rdi=ctx*, rsi=body, rdx=len, rcx=out, r8=cap,
;                             r9=out_len*) -> rax = status
; ============================================================================
default rel

%include "tls_handshake.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern tls_write_u24_be
extern tls_hs_set_alert

section .rodata

_lbl_derived:       db "derived"
%define LBL_DERIVED_LEN     7

_lbl_c_hs_traffic:  db "c hs traffic"
%define LBL_C_HS_LEN        12

_lbl_s_hs_traffic:  db "s hs traffic"
%define LBL_S_HS_LEN        12

_lbl_c_ap_traffic:  db "c ap traffic"
%define LBL_C_AP_LEN        12

_lbl_s_ap_traffic:  db "s ap traffic"
%define LBL_S_AP_LEN        12

_lbl_exp_master:    db "exp master"
%define LBL_EXP_LEN         10

_lbl_res_master:    db "res master"
%define LBL_RES_LEN         10

_lbl_key:           db "key"
%define LBL_KEY_LEN         3

_lbl_iv:            db "iv"
%define LBL_IV_LEN          2

_lbl_traffic_upd:   db "traffic upd"
%define LBL_TRAFFIC_UPD_LEN 11

_zeros_32:          times 32 db 0

section .text

global tls_hs_transcript_append
global tls_hs_transcript_hash
global tls_hs_hkdf_expand_label
global tls_hs_derive_secret
global tls_hs_derive_traffic_keys
global tls_hs_ks_init_early
global tls_hs_ks_derive_handshake
global tls_hs_ks_derive_application
global tls_hs_ks_derive_resumption
global tls_hs_key_update_step
global tls_hs_encode_key_update
global tls_hs_process_key_update

; ----------------------------------------------------------------------------
; tls_hs_transcript_append(rdi=ctx*, rsi=data, rdx=len) -> rax = status
; Purpose:   Appends handshake message bytes to ctx.transcript_buf.
; Inputs:    rdi = tls_hs_ctx*, rsi = data, rdx = byte length.
; Return:    rax = AEGIS_OK or AEGIS_ERR_OVERFLOW / AEGIS_ERR_INVAL.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_transcript_append:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r8, [r12 + tls_hs_ctx.transcript_len]
    mov r9, [r12 + tls_hs_ctx.transcript_cap]
    lea r10, [r8 + rdx]
    cmp r10, r8
    jb .overflow            ; integer wraparound check
    cmp r10, r9
    ja .overflow

    lea rdi, [r12 + tls_hs_ctx.transcript_buf]
    add rdi, r8
    ; rsi = data, rdx = len
    mov [r12 + tls_hs_ctx.transcript_len], r10
    call aegis_memcpy

.ok:
    xor rax, rax
    FN_EPILOGUE 0
.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_transcript_hash(rdi=ctx*, rsi=out32) -> rax = status
; Purpose:   Computes SHA-256 over ctx.transcript_buf[0..transcript_len).
; Inputs:    rdi = tls_hs_ctx*, rsi = out32 buffer.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_transcript_hash:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r8, [rdi + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r8, r8
    jz .inval

    mov rdx, rsi            ; out32
    mov rsi, [rdi + tls_hs_ctx.transcript_len]
    lea rdi, [rdi + tls_hs_ctx.transcript_buf]
    call [r8 + aegis_hash_vtable.sha256_hash]
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_hkdf_expand_label(rdi=ctx*, rsi=secret, rdx=lbl, rcx=llen,
;                          r8=c, r9=clen, [rsp+8]=out, [rsp+16]=olen)
; Purpose:   Delegates HKDF-Expand-Label to ctx.cfg.hash_vt.
; Inputs:    rdi=ctx*, rsi=secret, rdx=lbl, rcx=llen, r8=context, r9=clen,
;            [rsp+8]=out, [rsp+16]=olen.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_hkdf_expand_label:
    mov r10, [rsp + 8]      ; 7th arg: out
    mov r11, [rsp + 16]     ; 8th arg: olen
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, [rdi + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r12, r12
    jz .inval

    ; Remap to hash_vt.hkdf_expand_label(secret, lbl, llen, ctx, clen, out, olen)
    mov rdi, rsi            ; secret
    mov rsi, rdx            ; lbl
    mov rdx, rcx            ; llen
    mov rcx, r8             ; context
    mov r8, r9              ; clen
    mov r9, r10             ; out
    sub rsp, 8
    push r11                ; 7th arg: olen
    call [r12 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_derive_secret(rdi=ctx*, rsi=sec, rdx=lbl, rcx=llen, r8=th32, r9=out32)
; Purpose:   RFC 8446 §7.1 Derive-Secret(Secret, Label, Transcript-Hash).
; Inputs:    rdi=ctx*, rsi=sec, rdx=lbl, rcx=llen, r8=th32, r9=out32.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_derive_secret:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, [rdi + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r12, r12
    jz .inval

    mov rdi, rsi            ; secret
    mov rsi, rdx            ; lbl
    mov rdx, rcx            ; llen
    mov rcx, r8             ; th32
    mov r8, TLS_HS_HASH_LEN ; clen = 32
    ; r9 already out32
    sub rsp, 8
    push qword TLS_HS_HASH_LEN
    call [r12 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_derive_traffic_keys(rdi=ctx*, rsi=secret32, rdx=key_mat*) -> rax
; Purpose:   Derives AEAD key (16B or 32B) and 12B IV from traffic secret and
;            populates aegis_key_material (cipher_id, seq=0, seq_limit, flags).
; Inputs:    rdi = tls_hs_ctx*, rsi = secret32, rdx = aegis_key_material*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_derive_traffic_keys:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; secret32
    mov r14, rdx            ; key_mat*
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]

    ; Determine key length & seq_limit from ctx.selected_cipher
    mov ebx, 32             ; ChaCha20 key_len = 32
    mov rax, TLS_SEQ_LIMIT_CHACHA20
    mov ecx, [r12 + tls_hs_ctx.selected_cipher]
    cmp ecx, AEGIS_CIPHER_AES_128_GCM
    jne .set_meta
    mov ebx, 16             ; AES-128-GCM key_len = 16
    mov rax, TLS_SEQ_LIMIT_AES128_GCM

.set_meta:
    mov [r14 + aegis_key_material.cipher_id], ecx
    mov qword [r14 + aegis_key_material.seq], 0
    mov [r14 + aegis_key_material.seq_limit], rax
    mov qword [r14 + aegis_key_material.bytes_used], 0
    mov dword [r14 + aegis_key_material.flags], 1

    ; Clear full 32B key slot first
    lea rdi, [r14 + aegis_key_material.key]
    xor esi, esi
    mov rdx, 32
    call aegis_memset

    ; key = HKDF-Expand-Label(secret32, "key", 3, "", 0, key_mat.key, key_len)
    mov rdi, r13
    lea rsi, [rel _lbl_key]
    mov rdx, LBL_KEY_LEN
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [r14 + aegis_key_material.key]
    sub rsp, 8
    push rbx
    call [r15 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    test rax, rax
    js .err_out

    ; iv = HKDF-Expand-Label(secret32, "iv", 2, "", 0, key_mat.iv, 12)
    mov rdi, r13
    lea rsi, [rel _lbl_iv]
    mov rdx, LBL_IV_LEN
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [r14 + aegis_key_material.iv]
    sub rsp, 8
    push qword TLS_IV_LEN
    call [r15 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; _invoke_key_cb(rdi=ctx*, esi=dir, rdx=key_mat*) -> rax = status
; Purpose:   Invokes cfg.key_update_cb if non-NULL.
; Inputs:    rdi = tls_hs_ctx*, esi = TLS_KEY_DIR_*, rdx = aegis_key_material*.
; Return:    rax = AEGIS_OK or callback status.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
_invoke_key_cb:
    FN_PROLOGUE 0
    mov rax, [rdi + tls_hs_ctx.cfg + tls_hs_config.key_update_cb]
    test rax, rax
    jz .ok
    mov rcx, [rdi + tls_hs_ctx.cfg + tls_hs_config.key_update_ctx]
    mov rdi, rcx            ; cb_ctx
    ; esi = dir, rdx = key_mat*
    call rax
    FN_EPILOGUE 0
.ok:
    xor rax, rax
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_ks_init_early(rdi=ctx*) -> rax = status
; Purpose:   Computes early_secret = HKDF-Extract(0, 0) and
;            derived_early = Derive-Secret(early_secret, "derived", SHA256("")).
; Inputs:    rdi = tls_hs_ctx*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32 (empty_hash[32]).
; ----------------------------------------------------------------------------
tls_hs_ks_init_early:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r15, r15
    jz .inval

    ; early_secret = HKDF-Extract(zeros_32, zeros_32)
    lea rdi, [rel _zeros_32]
    mov rsi, TLS_HS_HASH_LEN
    lea rdx, [rel _zeros_32]
    mov rcx, TLS_HS_HASH_LEN
    lea r8, [r12 + tls_hs_ctx.early_secret]
    call [r15 + aegis_hash_vtable.hkdf_extract]
    test rax, rax
    js .err_out

    ; empty_hash = SHA256("", 0)
    lea rdi, [rel _zeros_32]
    xor esi, esi
    lea rdx, [rbp]
    call [r15 + aegis_hash_vtable.sha256_hash]
    test rax, rax
    js .err_out

    ; derived_early = Derive-Secret(early_secret, "derived", empty_hash)
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.early_secret]
    lea rdx, [rel _lbl_derived]
    mov rcx, LBL_DERIVED_LEN
    lea r8, [rbp]
    lea r9, [r12 + tls_hs_ctx.derived_early]
    call tls_hs_derive_secret
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_ks_derive_handshake(rdi=ctx*) -> rax = status
; Purpose:   Computes X25519 shared_secret, handshake_secret,
;            client_hs_traffic, server_hs_traffic, derived_hs, and installs
;            epoch 1 hs_read_key & hs_write_key.
; Inputs:    rdi = tls_hs_ctx* (after CH || SH are in transcript_buf).
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 32 (empty_hash[32]).
; ----------------------------------------------------------------------------
tls_hs_ks_derive_handshake:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r14, [r12 + tls_hs_ctx.cfg + tls_hs_config.kex_vt]
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r14, r14
    jz .inval
    test r15, r15
    jz .inval

    ; 1. X25519 shared secret
    lea rdi, [r12 + tls_hs_ctx.shared_secret]
    lea rsi, [r12 + tls_hs_ctx.local_x25519_priv]
    lea rdx, [r12 + tls_hs_ctx.peer_x25519_pub]
    call [r14 + aegis_kex_vtable.x25519_scalarmult]
    test rax, rax
    js .kex_fail

    ; Reject all-zero X25519 shared secret (RFC 7748 / RFC 8446 §7.4.2)
    xor eax, eax
    xor ecx, ecx
.chk_zero:
    cmp ecx, 32
    jae .chk_zero_done
    or al, [r12 + tls_hs_ctx.shared_secret + rcx]
    inc ecx
    jmp .chk_zero
.chk_zero_done:
    test al, al
    jz .kex_fail

    ; 2. handshake_secret = HKDF-Extract(derived_early, shared_secret)
    lea rdi, [r12 + tls_hs_ctx.derived_early]
    mov rsi, TLS_HS_HASH_LEN
    lea rdx, [r12 + tls_hs_ctx.shared_secret]
    mov rcx, TLS_HS_HASH_LEN
    lea r8, [r12 + tls_hs_ctx.handshake_secret]
    call [r15 + aegis_hash_vtable.hkdf_extract]
    test rax, rax
    js .err_out

    ; 3. th_ch_sh = Transcript-Hash(CH || SH)
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.th_ch_sh]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    ; 4. client_hs_traffic & server_hs_traffic
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.handshake_secret]
    lea rdx, [rel _lbl_c_hs_traffic]
    mov rcx, LBL_C_HS_LEN
    lea r8, [r12 + tls_hs_ctx.th_ch_sh]
    lea r9, [r12 + tls_hs_ctx.client_hs_traffic]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.handshake_secret]
    lea rdx, [rel _lbl_s_hs_traffic]
    mov rcx, LBL_S_HS_LEN
    lea r8, [r12 + tls_hs_ctx.th_ch_sh]
    lea r9, [r12 + tls_hs_ctx.server_hs_traffic]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    ; 5. derived_hs = Derive-Secret(handshake_secret, "derived", SHA256(""))
    lea rdi, [rel _zeros_32]
    xor esi, esi
    lea rdx, [rbp]
    call [r15 + aegis_hash_vtable.sha256_hash]
    test rax, rax
    js .err_out

    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.handshake_secret]
    lea rdx, [rel _lbl_derived]
    mov rcx, LBL_DERIVED_LEN
    lea r8, [rbp]
    lea r9, [r12 + tls_hs_ctx.derived_hs]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    ; 6. Derive hs_read_key & hs_write_key (epoch = 1)
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_SERVER
    je .srv_hs_keys

    ; Client: read = server_hs_traffic, write = client_hs_traffic
    lea r13, [r12 + tls_hs_ctx.server_hs_traffic]
    lea rbx, [r12 + tls_hs_ctx.client_hs_traffic]
    jmp .install_hs

.srv_hs_keys:
    ; Server: read = client_hs_traffic, write = server_hs_traffic
    lea r13, [r12 + tls_hs_ctx.client_hs_traffic]
    lea rbx, [r12 + tls_hs_ctx.server_hs_traffic]

.install_hs:
    mov rdi, r12
    mov rsi, r13
    lea rdx, [r12 + tls_hs_ctx.hs_read_key]
    call tls_hs_derive_traffic_keys
    test rax, rax
    js .err_out
    mov dword [r12 + tls_hs_ctx.hs_read_key + aegis_key_material.epoch], 1

    mov rdi, r12
    mov rsi, rbx
    lea rdx, [r12 + tls_hs_ctx.hs_write_key]
    call tls_hs_derive_traffic_keys
    test rax, rax
    js .err_out
    mov dword [r12 + tls_hs_ctx.hs_write_key + aegis_key_material.epoch], 1

    mov dword [r12 + tls_hs_ctx.key_epoch], 1
    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_HS_KEYS_READY

    mov rdi, r12
    mov esi, TLS_KEY_DIR_HS_READ
    lea rdx, [r12 + tls_hs_ctx.hs_read_key]
    call _invoke_key_cb
    test rax, rax
    js .err_out

    mov rdi, r12
    mov esi, TLS_KEY_DIR_HS_WRITE
    lea rdx, [r12 + tls_hs_ctx.hs_write_key]
    call _invoke_key_cb
    FN_EPILOGUE 32

.kex_fail:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_AUTH
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_ks_derive_application(rdi=ctx*) -> rax = status
; Purpose:   Derives master_secret, client_ap_traffic, server_ap_traffic, and
;            exporter_master using ctx.th_server_fin (Transcript-Hash up to
;            Server Finished, BEFORE Client Finished), and installs epoch 2
;            app_read_key & app_write_key.
; Inputs:    rdi = tls_hs_ctx* (ctx.th_server_fin must already be populated).
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_ks_derive_application:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r15, r15
    jz .inval

    ; 1. master_secret = HKDF-Extract(derived_hs, zeros_32)
    lea rdi, [r12 + tls_hs_ctx.derived_hs]
    mov rsi, TLS_HS_HASH_LEN
    lea rdx, [rel _zeros_32]
    mov rcx, TLS_HS_HASH_LEN
    lea r8, [r12 + tls_hs_ctx.master_secret]
    call [r15 + aegis_hash_vtable.hkdf_extract]
    test rax, rax
    js .err_out

    ; 2. client_ap_traffic, server_ap_traffic, exporter_master using th_server_fin
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.master_secret]
    lea rdx, [rel _lbl_c_ap_traffic]
    mov rcx, LBL_C_AP_LEN
    lea r8, [r12 + tls_hs_ctx.th_server_fin]
    lea r9, [r12 + tls_hs_ctx.client_ap_traffic]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.master_secret]
    lea rdx, [rel _lbl_s_ap_traffic]
    mov rcx, LBL_S_AP_LEN
    lea r8, [r12 + tls_hs_ctx.th_server_fin]
    lea r9, [r12 + tls_hs_ctx.server_ap_traffic]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.master_secret]
    lea rdx, [rel _lbl_exp_master]
    mov rcx, LBL_EXP_LEN
    lea r8, [r12 + tls_hs_ctx.th_server_fin]
    lea r9, [r12 + tls_hs_ctx.exporter_master]
    call tls_hs_derive_secret
    test rax, rax
    js .err_out

    ; 3. Derive app_read_key & app_write_key (epoch = 2)
    cmp dword [r12 + tls_hs_ctx.role], TLS_ROLE_SERVER
    je .srv_app_keys

    ; Client: read = server_ap_traffic, write = client_ap_traffic
    lea r13, [r12 + tls_hs_ctx.server_ap_traffic]
    lea rbx, [r12 + tls_hs_ctx.client_ap_traffic]
    jmp .install_app

.srv_app_keys:
    ; Server: read = client_ap_traffic, write = server_ap_traffic
    lea r13, [r12 + tls_hs_ctx.client_ap_traffic]
    lea rbx, [r12 + tls_hs_ctx.server_ap_traffic]

.install_app:
    mov rdi, r12
    mov rsi, r13
    lea rdx, [r12 + tls_hs_ctx.app_read_key]
    call tls_hs_derive_traffic_keys
    test rax, rax
    js .err_out
    mov dword [r12 + tls_hs_ctx.app_read_key + aegis_key_material.epoch], 2

    mov rdi, r12
    mov rsi, rbx
    lea rdx, [r12 + tls_hs_ctx.app_write_key]
    call tls_hs_derive_traffic_keys
    test rax, rax
    js .err_out
    mov dword [r12 + tls_hs_ctx.app_write_key + aegis_key_material.epoch], 2

    mov dword [r12 + tls_hs_ctx.key_epoch], 2
    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_APP_KEYS_READY

    mov rdi, r12
    mov esi, TLS_KEY_DIR_APP_READ
    lea rdx, [r12 + tls_hs_ctx.app_read_key]
    call _invoke_key_cb
    test rax, rax
    js .err_out

    mov rdi, r12
    mov esi, TLS_KEY_DIR_APP_WRITE
    lea rdx, [r12 + tls_hs_ctx.app_write_key]
    call _invoke_key_cb
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_ks_derive_resumption(rdi=ctx*) -> rax = status
; Purpose:   Derives resumption_master_secret using th_client_fin.
; Inputs:    rdi = tls_hs_ctx* (after Client Finished is in transcript).
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_ks_derive_resumption:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.th_client_fin]
    call tls_hs_transcript_hash
    test rax, rax
    js .err_out

    mov rdi, r12
    lea rsi, [r12 + tls_hs_ctx.master_secret]
    lea rdx, [rel _lbl_res_master]
    mov rcx, LBL_RES_LEN
    lea r8, [r12 + tls_hs_ctx.th_client_fin]
    lea r9, [r12 + tls_hs_ctx.resumption_master]
    call tls_hs_derive_secret
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_key_update_step(rdi=ctx*, esi=is_write_side) -> rax = status
; Purpose:   Rotates application traffic secret N -> N+1 via
;            HKDF-Expand-Label(secret, "traffic upd", "", 32) and installs
;            the new directional key + IV, preserving all Win64/SysV registers.
; Inputs:    rdi = tls_hs_ctx*, esi = 1 (write side) or 0 (read side).
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11 (preserves rbx,rbp,r12..r15,xmm6..15).
; Stack:     FN_PROLOGUE 32 + WIN64_SAVE_XMM6_15.
; ----------------------------------------------------------------------------
tls_hs_key_update_step:
    FN_PROLOGUE 32
    WIN64_SAVE_XMM6_15
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r13d, esi           ; is_write_side
    mov r15, [r12 + tls_hs_ctx.cfg + tls_hs_config.hash_vt]
    test r15, r15
    jz .inval

    test dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_APP_KEYS_READY
    jz .bad_state

    ; Select secret pointer & key_material pointer based on role and direction
    mov eax, [r12 + tls_hs_ctx.role]
    xor eax, r13d           ; (role == SERVER) ^ (write == 1):
                            ; Client write (0^1=1) -> client_ap_traffic
                            ; Server read  (1^0=1) -> client_ap_traffic
                            ; Client read  (0^0=0) -> server_ap_traffic
                            ; Server write (1^1=0) -> server_ap_traffic
    test eax, eax
    jz .use_server_ap
    lea r14, [r12 + tls_hs_ctx.client_ap_traffic]
    jmp .sel_kmat
.use_server_ap:
    lea r14, [r12 + tls_hs_ctx.server_ap_traffic]

.sel_kmat:
    test r13d, r13d
    jz .read_kmat
    lea rbx, [r12 + tls_hs_ctx.app_write_key]
    mov r13d, TLS_KEY_DIR_APP_WRITE
    jmp .do_rotate
.read_kmat:
    lea rbx, [r12 + tls_hs_ctx.app_read_key]
    mov r13d, TLS_KEY_DIR_APP_READ

.do_rotate:
    ; next_secret = HKDF-Expand-Label(secret, "traffic upd", 11, "", 0, rbp, 32)
    mov rdi, r14
    lea rsi, [rel _lbl_traffic_upd]
    mov rdx, LBL_TRAFFIC_UPD_LEN
    xor ecx, ecx
    xor r8d, r8d
    mov r9, rbp             ; out = [rbp + 0..31]
    sub rsp, 8
    push qword TLS_HS_HASH_LEN
    call [r15 + aegis_hash_vtable.hkdf_expand_label]
    add rsp, 16
    test rax, rax
    js .wipe_err

    ; Overwrite secret in ctx using SSE2 16-byte moves
    movdqu xmm6, [rbp]
    movdqu xmm7, [rbp + 16]
    movdqu [r14], xmm6
    movdqu [r14 + 16], xmm7
    pxor xmm6, xmm6
    pxor xmm7, xmm7

    ; Zeroize stack secret
    mov rdi, rbp
    mov rsi, TLS_HS_HASH_LEN
    call aegis_zeroize

    ; Save old epoch, derive new keys, increment epoch
    mov r15d, [rbx + aegis_key_material.epoch]
    inc r15d

    mov rdi, r12
    mov rsi, r14
    mov rdx, rbx
    call tls_hs_derive_traffic_keys
    test rax, rax
    js .err_out

    mov [rbx + aegis_key_material.epoch], r15d
    cmp r15d, [r12 + tls_hs_ctx.key_epoch]
    jbe .cb
    mov [r12 + tls_hs_ctx.key_epoch], r15d

.cb:
    mov rdi, r12
    mov esi, r13d
    mov rdx, rbx
    call _invoke_key_cb
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 32

.wipe_err:
    mov rbx, rax
    mov rdi, rbp
    mov rsi, TLS_HS_HASH_LEN
    call aegis_zeroize
    mov rax, rbx
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 32

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_hs_encode_key_update(rdi=ctx*, esi=req, rdx=out, rcx=cap, r8=out_len*)
; Purpose:   Encodes a 5-byte KeyUpdate handshake message (type 24, len 1, req).
; Inputs:    rdi = ctx*, esi = 0 or 1, rdx = out, rcx = cap, r8 = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_encode_key_update:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval
    test r8, r8
    jz .inval
    cmp esi, TLS_KEY_UPDATE_REQUESTED
    ja .inval
    cmp rcx, (TLS_HS_HDR_LEN + 1)
    jb .overflow

    mov r12, rdx
    mov r13d, esi
    mov r14, r8

    mov byte [r12], TLS_HS_KEY_UPDATE
    lea rdi, [r12 + 1]
    mov esi, 1
    call tls_write_u24_be
    mov [rax], r13b

    mov qword [r14], (TLS_HS_HDR_LEN + 1)
    xor rax, rax
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_hs_process_key_update(rdi=ctx*, rsi=body, rdx=body_len,
;                           rcx=out, r8=cap, r9=out_len*) -> rax = status
; Purpose:   Processes a received KeyUpdate message: rotates app_read_key, and
;            if update_requested == 1, rotates app_write_key and emits a
;            reciprocal KeyUpdate(0) into out (if provided).
; Inputs:    rdi = ctx*, rsi = body, rdx = body_len, rcx = out, r8 = cap,
;            r9 = out_len*.
; Return:    rax = AEGIS_OK or negative error code.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
tls_hs_process_key_update:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rcx            ; out
    mov r14, r8             ; cap
    mov r15, r9             ; out_len*

    test r15, r15
    jz .chk_len
    mov qword [r15], 0

.chk_len:
    cmp rdx, 1
    jne .decode_err
    movzx ebx, byte [rsi]   ; request_update
    cmp ebx, TLS_KEY_UPDATE_REQUESTED
    ja .illegal_param

    ; 1. Rotate peer's application read key
    mov rdi, r12
    xor esi, esi            ; is_write_side = 0
    call tls_hs_key_update_step
    test rax, rax
    js .err_out

    ; 2. If update_requested == 0, we are done (transition back to CONNECTED)
    test ebx, ebx
    jz .done_connected

    ; 3. Reciprocal KeyUpdate: rotate our write key and emit KeyUpdate(0)
    or dword [r12 + tls_hs_ctx.flags], TLS_CTX_FLAG_KU_RECIPROCAL
    mov rdi, r12
    mov esi, 1              ; is_write_side = 1
    call tls_hs_key_update_step
    test rax, rax
    js .err_out

    test r13, r13
    jz .defer_send
    test r15, r15
    jz .defer_send

    mov rdi, r12
    mov esi, TLS_KEY_UPDATE_NOT_REQUESTED
    mov rdx, r13
    mov rcx, r14
    mov r8, r15
    call tls_hs_encode_key_update
    test rax, rax
    js .err_out
    mov byte [r12 + tls_hs_ctx.pending_ku_send], 0
    jmp .done_connected

.defer_send:
    mov byte [r12 + tls_hs_ctx.pending_ku_send], 1

.done_connected:
    mov dword [r12 + tls_hs_ctx.state], TLS_STATE_CONNECTED
    xor rax, rax
    FN_EPILOGUE 0

.illegal_param:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_ILLEGAL_PARAMETER
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.decode_err:
    mov rdi, r12
    mov esi, TLS_ALERT_LEVEL_FATAL
    mov edx, TLS_ALERT_DECODE_ERROR
    mov rcx, AEGIS_ERR_PROTOCOL
    call tls_hs_set_alert
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    FN_EPILOGUE 0
