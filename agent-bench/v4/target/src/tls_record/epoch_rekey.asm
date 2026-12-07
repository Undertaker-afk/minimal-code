; ============================================================================
; tls_record/epoch_rekey.asm — Epoch State, KeyUpdate Rekeying, Seal & Open
; ============================================================================
; Implements:
;   - tls_record_ctx lifecycle (init, reset, destroy with full zeroization)
;   - Directional (rx/tx) key installation & HKDF-Expand-Label derivation
;   - Live KeyUpdate two-phase (stage/commit) and atomic key rotation
;     (resets seq=0, increments epoch, toggles key_phase, zeroizes old keys)
;   - KeyUpdate handshake message codec (RFC 8446 §4.6.3)
;   - tls_record_seal / tls_record_seal_padded / tls_record_seal_ring
;   - tls_record_open / tls_record_open_ring (with CCS middlebox skip)
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "vtable.inc"
%include "tls_record.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize
extern aegis_ring_avail_read
extern aegis_ring_avail_write
extern aegis_ring_write

extern tls_record_cipher_is_valid
extern tls_record_cipher_key_len
extern tls_record_ct_is_valid_wire
extern tls_record_hdr_parse
extern tls_record_hdr_write
extern tls_record_hdr_validate
extern tls_record_acc_init
extern tls_record_acc_reset
extern tls_record_ring_pull_frame

extern tls_nonce_build_from_km
extern tls_seq_init
extern tls_seq_check_available
extern tls_seq_advance
extern tls_seq_set_limit

extern tls_inner_build
extern tls_inner_build_policy
extern tls_inner_parse

section .rodata
_lbl_key:           db "key"
_lbl_iv:            db "iv"
_lbl_traffic_upd:   db "traffic upd"

section .text
global tls_record_ctx_init
global tls_record_ctx_reset
global tls_record_ctx_destroy
global tls_record_install_key
global tls_record_set_traffic_secret
global tls_record_stage_key
global tls_record_commit_key
global tls_record_rotate_key
global tls_record_get_epoch
global tls_record_get_key_phase
global tls_record_get_seq
global tls_record_set_seq_limit
global tls_record_seal
global tls_record_seal_padded
global tls_record_open
global tls_record_open_ring
global tls_record_seal_ring
global tls_record_build_key_update
global tls_record_parse_key_update

; ----------------------------------------------------------------------------
; Internal helper: _get_epoch_dir(rdi=ctx, esi=dir) -> rax = tls_epoch_state* or 0
; ----------------------------------------------------------------------------
_get_epoch_dir:
    test rdi, rdi
    jz .bad
    cmp esi, TLS_DIR_RX
    je .rx
    cmp esi, TLS_DIR_TX
    je .tx
.bad:
    xor eax, eax
    ret
.rx:
    lea rax, [rdi + tls_record_ctx.rx]
    ret
.tx:
    lea rax, [rdi + tls_record_ctx.tx]
    ret

; ----------------------------------------------------------------------------
; Internal helper: _derive_key_iv(rdi=hash_vtbl, rsi=secret32, edx=cipher_id,
;                                 rcx=key_out32, r8=iv_out12) -> rax = status
; Derives TLS 1.3 traffic key and 12-byte IV via HKDF-Expand-Label.
; ----------------------------------------------------------------------------
_derive_key_iv:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval
    test r8, r8
    jz .inval

    mov r12, rdi            ; hash_vtbl
    mov r13, rsi            ; secret32
    mov r14, rcx            ; key_out32
    mov r15, r8             ; iv_out12

    mov edi, edx
    call tls_record_cipher_key_len
    test rax, rax
    jle .unsupported
    mov rbx, rax            ; key_len (16 or 32)

    mov rax, [r12 + aegis_hash_vtable.hkdf_expand_label]
    test rax, rax
    jz .unsupported
    mov [rbp], rax          ; save fn ptr

    ; Zeroize key_out32 first so unused bytes for AES-128 are 0
    mov rdi, r14
    mov rsi, TLS_KEY_MAX_LEN
    call aegis_zeroize

    ; hkdf_expand_label(secret, "key", 3, "", 0, key_out, key_len)
    mov rdi, r13
    lea rsi, [rel _lbl_key]
    mov rdx, 3
    xor ecx, ecx
    xor r8d, r8d
    mov r9, r14
    sub rsp, 8
    push rbx                ; arg 7: key_len
    mov rax, [rbp]
    call rax
    add rsp, 16
    test rax, rax
    js .done

    ; hkdf_expand_label(secret, "iv", 2, "", 0, iv_out, 12)
    mov rdi, r13
    lea rsi, [rel _lbl_iv]
    mov rdx, 2
    xor ecx, ecx
    xor r8d, r8d
    mov r9, r15
    sub rsp, 8
    push qword TLS_REC_NONCE_LEN
    mov rax, [rbp]
    call rax
    add rsp, 16
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_ctx_init(rdi=ctx, rsi=aead_vtbl, rdx=hash_vtbl, rcx=env_cbs,
;                     r8=flags) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose  : Initialize a tls_record_ctx for epoch 0 plaintext/encrypted TLS 1.3.
; Inputs   : rdi = tls_record_ctx*
;            rsi = const aegis_aead_vtable* (nullable for epoch 0 only)
;            rdx = const aegis_hash_vtable* (nullable if no HKDF rotation)
;            rcx = const aegis_env_cbs* (nullable)
;            r8  = u64 TLS_CTX_F_* flags
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: r9, r10, r11
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ctx_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    mov rdi, r12
    mov rsi, TLS_RECORD_CTX_SIZE
    call aegis_zeroize

    mov [r12 + tls_record_ctx.aead_vtbl], r13
    mov [r12 + tls_record_ctx.hash_vtbl], r14
    mov [r12 + tls_record_ctx.env_cbs], r15
    or rbx, TLS_CTX_F_INITIALIZED
    mov [r12 + tls_record_ctx.flags], rbx
    mov dword [r12 + tls_record_ctx.pad_policy], TLS_PAD_NONE
    mov dword [r12 + tls_record_ctx.pad_param], 0
    mov dword [r12 + tls_record_ctx.max_ccs], TLS_REC_DEFAULT_MAX_CCS

    lea rdi, [r12 + tls_record_ctx.rx_acc]
    call tls_record_acc_init

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_ctx_reset(rdi=ctx) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose  : Reset epoch state, stats, and scratch buffers while preserving
;            vtables, env_cbs, and configuration flags.
; Inputs   : rdi = tls_record_ctx*
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx, rdx, rsi
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ctx_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi

    lea rdi, [r12 + tls_record_ctx.rx]
    mov rsi, TLS_EPOCH_STATE_SIZE * 2
    call aegis_zeroize

    lea rdi, [r12 + tls_record_ctx.rx_acc]
    call tls_record_acc_reset

    lea rdi, [r12 + tls_record_ctx.stats]
    mov rsi, TLS_RECORD_STATS_SIZE
    call aegis_zeroize

    lea rdi, [r12 + tls_record_ctx.scratch_tx]
    mov rsi, TLS_REC_MAX_CIPHERTEXT * 2
    call aegis_zeroize

    and qword [r12 + tls_record_ctx.flags], ~(TLS_CTX_F_CLOSED_RX | TLS_CTX_F_CLOSED_TX | TLS_CTX_F_FATAL_ERR)
    mov qword [r12 + tls_record_ctx.last_error], 0
    mov word [r12 + tls_record_ctx.last_alert_level], 0

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_ctx_destroy(rdi=ctx) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; Purpose  : Securely zeroize the entire tls_record_ctx including all keys.
; Inputs   : rdi = tls_record_ctx*
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL
; Clobbered: rcx, rdx, rsi
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_ctx_destroy:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, TLS_RECORD_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_install_key(rdi=ctx, esi=dir, edx=cipher_id, ecx=epoch,
;                        r8=key, r9=iv) -> rax = AEGIS_OK or err
; Purpose  : Install raw symmetric key and 12-byte IV for direction (rx/tx)
;            and reset seq = 0 for the new epoch.
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_DIR_RX (0) or TLS_DIR_TX (1)
;            edx = AEGIS_CIPHER_CHACHA20_POLY1305 or AEGIS_CIPHER_AES_128_GCM
;            ecx = u32 epoch (>= 1)
;            r8  = const uint8_t* key
;            r9  = const uint8_t* iv (12 bytes)
; Return   : rax = AEGIS_OK or negative error
; Clobbered: r10, r11
; Stack    : 16 bytes local
; ----------------------------------------------------------------------------
tls_record_install_key:
    FN_PROLOGUE 16
    test r8, r8
    jz .inval
    test r9, r9
    jz .inval

    mov r12, rdi            ; ctx
    mov r13d, edx           ; cipher_id
    mov r14d, ecx           ; epoch
    mov [rbp], r8           ; key
    mov [rbp + 8], r9       ; iv

    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov r15, rax            ; epoch_state*

    mov edi, r13d
    call tls_record_cipher_key_len
    test rax, rax
    jle .unsupported
    mov rbx, rax            ; key_len (16 or 32)

    ; Zeroize superseded active key material before installing new key
    lea rdi, [r15 + tls_epoch_state.active]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    mov [r15 + tls_epoch_state.active + aegis_key_material.cipher_id], r13d
    mov [r15 + tls_epoch_state.active + aegis_key_material.epoch], r14d
    mov dword [r15 + tls_epoch_state.active + aegis_key_material.flags], TLS_KEY_F_ACTIVE

    ; Copy key (16 or 32 bytes)
    lea rdi, [r15 + tls_epoch_state.active + aegis_key_material.key]
    mov rsi, [rbp]
    mov rdx, rbx
    call aegis_memcpy

    ; Copy 12-byte IV
    lea rdi, [r15 + tls_epoch_state.active + aegis_key_material.iv]
    mov rsi, [rbp + 8]
    mov rdx, TLS_REC_NONCE_LEN
    call aegis_memcpy

    ; Reset sequence counter = 0
    lea rdi, [r15 + tls_epoch_state.active]
    xor esi, esi
    xor edx, edx
    call tls_seq_init

    mov dword [r15 + tls_epoch_state.key_phase], 0
    xor eax, eax
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_set_traffic_secret(rdi=ctx, esi=dir, edx=cipher_id, ecx=epoch,
;                               r8=secret32) -> rax = AEGIS_OK or err
; Purpose  : Store 32-byte traffic secret, derive key/IV via HKDF-Expand-Label,
;            and install them for the given direction and epoch.
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_DIR_RX or TLS_DIR_TX
;            edx = cipher_id
;            ecx = epoch
;            r8  = const uint8_t* secret32 (32 bytes)
; Return   : rax = AEGIS_OK or negative error
; Clobbered: r9, r10, r11
; Stack    : 64 bytes local (key32 + iv12 + scratch)
; ----------------------------------------------------------------------------
tls_record_set_traffic_secret:
    FN_PROLOGUE 64
    test rdi, rdi
    jz .inval
    test r8, r8
    jz .inval

    mov r12, rdi            ; ctx
    mov r13d, esi           ; dir
    mov r14d, edx           ; cipher_id
    mov r15d, ecx           ; epoch
    mov rbx, r8             ; secret32

    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov [rbp + 48], rax     ; epoch_state*

    ; Save traffic_secret in epoch_state
    lea rdi, [rax + tls_epoch_state.traffic_secret]
    mov rsi, rbx
    mov rdx, TLS_REC_SECRET_LEN
    call aegis_memcpy

    ; Derive key[0..32) at [rbp+0] and iv[0..12) at [rbp+32]
    mov rdi, [r12 + tls_record_ctx.hash_vtbl]
    mov rsi, rbx
    mov edx, r14d
    lea rcx, [rbp + 0]
    lea r8, [rbp + 32]
    call _derive_key_iv
    test rax, rax
    js .scrub

    mov rdi, r12
    mov esi, r13d
    mov edx, r14d
    mov ecx, r15d
    lea r8, [rbp + 0]
    lea r9, [rbp + 32]
    call tls_record_install_key

.scrub:
    mov rbx, rax
    lea rdi, [rbp + 0]
    mov rsi, 48
    call aegis_zeroize
    mov rax, rbx
    FN_EPILOGUE 64
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; tls_record_stage_key(rdi=ctx, esi=dir, rdx=new_secret, ecx=cipher_id) -> rax
; Purpose  : Derive and stage next-generation key material into epoch.pending
;            without disturbing active keys. If new_secret == NULL, derives
;            application_traffic_secret_N+1 via HKDF-Expand-Label("traffic upd").
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_DIR_RX or TLS_DIR_TX
;            rdx = const uint8_t* new_secret (32 bytes, or NULL for KeyUpdate)
;            ecx = cipher_id (if 0, reuses active.cipher_id)
; Return   : rax = AEGIS_OK or negative error
; Clobbered: r8..r11
; Stack    : 80 bytes local (key32 + iv12 + derived_secret32)
; ----------------------------------------------------------------------------
tls_record_stage_key:
    FN_PROLOGUE 80
    test rdi, rdi
    jz .inval

    mov r12, rdi            ; ctx
    mov r13, rdx            ; new_secret (nullable)
    mov r14d, ecx           ; cipher_id

    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov r15, rax            ; epoch_state*

    ; If cipher_id == 0, inherit active.cipher_id
    test r14d, r14d
    jnz .chk_cipher
    mov r14d, [r15 + tls_epoch_state.active + aegis_key_material.cipher_id]
.chk_cipher:
    mov edi, r14d
    call tls_record_cipher_key_len
    test rax, rax
    jle .unsupported
    mov rbx, rax            ; key_len

    mov rax, [r12 + tls_record_ctx.hash_vtbl]
    test rax, rax
    jz .unsupported

    ; If new_secret == NULL, derive pending_secret = HKDF-Expand-Label(traffic_secret, "traffic upd", "", 32)
    test r13, r13
    jnz .have_secret

    mov rax, [rax + aegis_hash_vtable.hkdf_expand_label]
    test rax, rax
    jz .unsupported
    lea rdi, [r15 + tls_epoch_state.traffic_secret]
    lea rsi, [rel _lbl_traffic_upd]
    mov rdx, 11
    xor ecx, ecx
    xor r8d, r8d
    lea r9, [rbp + 48]      ; derived_secret32
    sub rsp, 8
    push qword TLS_REC_SECRET_LEN
    call rax
    add rsp, 16
    test rax, rax
    js .scrub
    lea r13, [rbp + 48]

.have_secret:
    ; Store pending_secret
    lea rdi, [r15 + tls_epoch_state.pending_secret]
    mov rsi, r13
    mov rdx, TLS_REC_SECRET_LEN
    call aegis_memcpy

    ; Derive pending key & IV
    mov rdi, [r12 + tls_record_ctx.hash_vtbl]
    mov rsi, r13
    mov edx, r14d
    lea rcx, [rbp + 0]      ; key32
    lea r8, [rbp + 32]      ; iv12
    call _derive_key_iv
    test rax, rax
    js .scrub

    ; Populate epoch_state.pending
    lea rdi, [r15 + tls_epoch_state.pending]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    mov [r15 + tls_epoch_state.pending + aegis_key_material.cipher_id], r14d
    mov eax, [r15 + tls_epoch_state.active + aegis_key_material.epoch]
    inc eax
    mov [r15 + tls_epoch_state.pending + aegis_key_material.epoch], eax
    mov dword [r15 + tls_epoch_state.pending + aegis_key_material.flags], TLS_KEY_F_ACTIVE

    lea rdi, [r15 + tls_epoch_state.pending + aegis_key_material.key]
    lea rsi, [rbp + 0]
    mov rdx, rbx
    call aegis_memcpy

    lea rdi, [r15 + tls_epoch_state.pending + aegis_key_material.iv]
    lea rsi, [rbp + 32]
    mov rdx, TLS_REC_NONCE_LEN
    call aegis_memcpy

    ; Inherit seq_limit from active key material, reset seq = 0
    mov rdx, [r15 + tls_epoch_state.active + aegis_key_material.seq_limit]
    lea rdi, [r15 + tls_epoch_state.pending]
    xor esi, esi
    call tls_seq_init

    mov dword [r15 + tls_epoch_state.pending_valid], 1
    mov dword [r15 + tls_epoch_state.rekey_pending], 1
    xor eax, eax

.scrub:
    mov rbx, rax
    lea rdi, [rbp + 0]
    mov rsi, 80
    call aegis_zeroize
    mov rax, rbx
    FN_EPILOGUE 80
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 80
.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 80

; ----------------------------------------------------------------------------
; tls_record_commit_key(rdi=ctx, esi=dir) -> rax = AEGIS_OK or err
; Purpose  : Activate staged pending key material, toggle key_phase,
;            reset seq=0, and securely zeroize superseded key material.
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_DIR_RX or TLS_DIR_TX
; Return   : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE
; Clobbered: rcx, rdx, r8..r11
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_commit_key:
    FN_PROLOGUE 0
    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov r12, rax            ; epoch_state*

    cmp dword [r12 + tls_epoch_state.pending_valid], 1
    jne .bad_state

    ; Zeroize superseded active key material & traffic secret
    lea rdi, [r12 + tls_epoch_state.active]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    lea rdi, [r12 + tls_epoch_state.traffic_secret]
    mov rsi, TLS_REC_SECRET_LEN
    call aegis_zeroize

    ; Promote pending -> active
    lea rdi, [r12 + tls_epoch_state.active]
    lea rsi, [r12 + tls_epoch_state.pending]
    mov rdx, AEGIS_KEY_MATERIAL_SIZE
    call aegis_memcpy

    lea rdi, [r12 + tls_epoch_state.traffic_secret]
    lea rsi, [r12 + tls_epoch_state.pending_secret]
    mov rdx, TLS_REC_SECRET_LEN
    call aegis_memcpy

    ; Zeroize pending buffers
    lea rdi, [r12 + tls_epoch_state.pending]
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    lea rdi, [r12 + tls_epoch_state.pending_secret]
    mov rsi, TLS_REC_SECRET_LEN
    call aegis_zeroize

    xor dword [r12 + tls_epoch_state.key_phase], 1
    mov dword [r12 + tls_epoch_state.pending_valid], 0
    mov dword [r12 + tls_epoch_state.rekey_pending], 0
    inc qword [r12 + tls_epoch_state.rotations]

    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_rotate_key(rdi=ctx, esi=dir, rdx=new_secret, ecx=cipher_id) -> rax
; Purpose  : Atomically stage and commit next-epoch key material (KeyUpdate),
;            resetting seq=0, incrementing epoch, and zeroizing the old key.
; Inputs   : rdi = tls_record_ctx*
;            esi = TLS_DIR_RX or TLS_DIR_TX
;            rdx = const uint8_t* new_secret (or NULL to derive "traffic upd")
;            ecx = cipher_id (or 0 to reuse active cipher_id)
; Return   : rax = AEGIS_OK or negative error
; Clobbered: r8..r11
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_rotate_key:
    FN_PROLOGUE 0
    mov r12, rdi
    mov r13d, esi
    call tls_record_stage_key
    test rax, rax
    js .done
    mov rdi, r12
    mov esi, r13d
    call tls_record_commit_key
.done:
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; tls_record_get_epoch(rdi=ctx, esi=dir) -> rax = epoch or err
; ----------------------------------------------------------------------------
tls_record_get_epoch:
    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov eax, [rax + tls_epoch_state.active + aegis_key_material.epoch]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_get_key_phase(rdi=ctx, esi=dir) -> rax = key_phase (0/1) or err
; ----------------------------------------------------------------------------
tls_record_get_key_phase:
    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov eax, [rax + tls_epoch_state.key_phase]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_get_seq(rdi=ctx, esi=dir) -> rax = seq or err
; ----------------------------------------------------------------------------
tls_record_get_seq:
    call _get_epoch_dir
    test rax, rax
    jz .inval
    mov rax, [rax + tls_epoch_state.active + aegis_key_material.seq]
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; tls_record_set_seq_limit(rdi=ctx, esi=dir, rdx=limit) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
tls_record_set_seq_limit:
    call _get_epoch_dir
    test rax, rax
    jz .inval
    lea rdi, [rax + tls_epoch_state.active]
    mov rsi, rdx
    jmp tls_seq_set_limit
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; Internal helper: _seal_with_pad(rdi=ctx, esi=ct, rdx=pt, rcx=pt_len,
;                                 r8=out_buf, r9=out_cap,
;                                 [rsp+8]=use_explicit_pad, [rsp+16]=pad_len)
; ----------------------------------------------------------------------------
_seal_core:
    FN_PROLOGUE 32
    ; Stack args from caller: [rbp + 32 + 56] = use_explicit_pad (0/1)
    ;                         [rbp + 32 + 64] = explicit_pad_len
    ; Wait: FN_PROLOGUE 32 pushes 6 regs (48B) + sub (8+32=40B) + retaddr (8B)
    ; So caller's [rsp+8] is at [rbp + 40 + 48 + 8] = [rbp + 96]!
    test rdi, rdi
    jz .err_inval
    test r8, r8
    jz .err_inval
    test rcx, rcx
    jz .chk_init
    test rdx, rdx
    jz .err_inval

.chk_init:
    test qword [rdi + tls_record_ctx.flags], TLS_CTX_F_INITIALIZED
    jz .err_bad_state
    test qword [rdi + tls_record_ctx.flags], (TLS_CTX_F_CLOSED_TX | TLS_CTX_F_FATAL_ERR)
    jnz .err_closed

    cmp rcx, TLS_REC_MAX_PLAINTEXT
    ja .err_overflow

    mov r12, rdi            ; ctx
    mov r13d, esi           ; ct
    mov r14, rdx            ; pt
    mov r15, rcx            ; pt_len
    mov rbx, r8             ; out_buf
    mov [rbp + 16], r9      ; out_cap

    mov eax, [r12 + tls_record_ctx.tx + tls_epoch_state.active + aegis_key_material.cipher_id]
    cmp eax, AEGIS_CIPHER_NONE
    jne .encrypted

    ; ---- Epoch 0: Plaintext record ----
    cmp r13d, TLS_CT_APPLICATION_DATA
    je .err_proto
    lea rax, [r15 + TLS_REC_HDR_BYTES]
    cmp [rbp + 16], rax
    jb .err_nomem

    mov edi, r13d
    mov esi, TLS_VER_TLS12
    mov rdx, r15
    mov rcx, rbx
    call tls_record_hdr_write
    test rax, rax
    js .done

    test r15, r15
    jz .plain_stats
    lea rdi, [rbx + TLS_REC_HDR_BYTES]
    mov rsi, r14
    mov rdx, r15
    call aegis_memcpy

.plain_stats:
    inc qword [r12 + tls_record_ctx.tx + tls_epoch_state.total_records]
    add [r12 + tls_record_ctx.tx + tls_epoch_state.total_bytes], r15
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.tx_records]
    add [r12 + tls_record_ctx.stats + tls_record_stats.tx_bytes], r15
    lea rax, [r15 + TLS_REC_HDR_BYTES]
    FN_EPILOGUE 32

.encrypted:
    mov rax, [r12 + tls_record_ctx.aead_vtbl]
    test rax, rax
    jz .err_bad_state
    mov rax, [rax + aegis_aead_vtable.seal]
    test rax, rax
    jz .err_bad_state
    mov [rbp + 24], rax     ; save aead.seal fn

    ; Check sequence availability
    lea rdi, [r12 + tls_record_ctx.tx + tls_epoch_state.active]
    call tls_seq_check_available
    test rax, rax
    js .done

    ; Build TLSInnerPlaintext into ctx.scratch_tx
    mov rax, [rbp + 96]     ; use_explicit_pad
    test rax, rax
    jnz .explicit_pad

    mov rdi, r12
    mov rsi, r14
    mov rdx, r15
    mov ecx, r13d
    lea r8, [r12 + tls_record_ctx.scratch_tx]
    mov r9, TLS_REC_MAX_INNER_PT
    call tls_inner_build_policy
    jmp .chk_inner

.explicit_pad:
    mov rdi, r14
    mov rsi, r15
    mov edx, r13d
    mov rcx, [rbp + 104]    ; explicit_pad_len
    lea r8, [r12 + tls_record_ctx.scratch_tx]
    mov r9, TLS_REC_MAX_INNER_PT
    call tls_inner_build

.chk_inner:
    test rax, rax
    js .done
    mov r13, rax            ; inner_len

    ; cipher_payload_len = inner_len + 16, wire_len = 5 + cipher_payload_len
    lea r14, [r13 + TLS_REC_TAG_LEN]
    lea rax, [r14 + TLS_REC_HDR_BYTES]
    cmp [rbp + 16], rax
    jb .err_nomem_scrub

    ; Write 5-byte TLSCiphertext header (AAD) to out_buf[0..5)
    mov edi, TLS_CT_APPLICATION_DATA
    mov esi, TLS_VER_TLS12
    mov rdx, r14
    mov rcx, rbx
    call tls_record_hdr_write
    test rax, rax
    js .scrub_tx

    ; Build 12-byte nonce at [rbp + 0]
    lea rdi, [r12 + tls_record_ctx.tx + tls_epoch_state.active]
    lea rsi, [rbp + 0]
    call tls_nonce_build_from_km
    test rax, rax
    js .scrub_tx

    ; Call aead_vtbl.seal(km, nonce12, aad5, 5, inner_pt, inner_len, ct_out, tag16_out)
    lea rdi, [r12 + tls_record_ctx.tx + tls_epoch_state.active]
    lea rsi, [rbp + 0]
    mov rdx, rbx
    mov rcx, TLS_REC_HDR_BYTES
    lea r8, [r12 + tls_record_ctx.scratch_tx]
    mov r9, r13
    lea r10, [rbx + TLS_REC_HDR_BYTES + r13]    ; tag16_out
    lea r11, [rbx + TLS_REC_HDR_BYTES]          ; ct_out
    push r10
    push r11
    mov rax, [rbp + 24]
    call rax
    add rsp, 16
    test rax, rax
    js .scrub_tx

    ; Advance TX sequence number
    lea rdi, [r12 + tls_record_ctx.tx + tls_epoch_state.active]
    call tls_seq_advance
    test rax, rax
    js .scrub_tx

    ; Update stats
    inc qword [r12 + tls_record_ctx.tx + tls_epoch_state.total_records]
    add [r12 + tls_record_ctx.tx + tls_epoch_state.total_bytes], r15
    add [r12 + tls_record_ctx.tx + tls_epoch_state.active + aegis_key_material.bytes_used], r15
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.tx_records]
    add [r12 + tls_record_ctx.stats + tls_record_stats.tx_bytes], r15

    ; Scrub nonce & scratch_tx, return 5 + cipher_payload_len
    lea rdi, [rbp + 0]
    mov rsi, 16
    call aegis_zeroize
    lea rdi, [r12 + tls_record_ctx.scratch_tx]
    mov rsi, r13
    call aegis_zeroize

    lea rax, [r14 + TLS_REC_HDR_BYTES]
    FN_EPILOGUE 32

.err_nomem_scrub:
    mov r14, AEGIS_ERR_NOMEM
    jmp .scrub_err
.scrub_tx:
    mov r14, rax
.scrub_err:
    lea rdi, [rbp + 0]
    mov rsi, 16
    call aegis_zeroize
    lea rdi, [r12 + tls_record_ctx.scratch_tx]
    mov rsi, r13
    call aegis_zeroize
    mov rax, r14
.done:
    FN_EPILOGUE 32
.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32
.err_bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 32
.err_closed:
    mov rax, AEGIS_ERR_CLOSED
    FN_EPILOGUE 32
.err_overflow:
    mov rax, AEGIS_ERR_RECORD_OVERFLOW
    FN_EPILOGUE 32
.err_proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32
.err_nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_record_seal(rdi=ctx, esi=ct, rdx=pt, rcx=pt_len, r8=out_buf, r9=out_cap)
; Purpose  : Seal a TLS 1.3 record using ctx's configured padding policy.
;            In epoch 0, emits plaintext record; in epoch >= 1, frames
;            TLSInnerPlaintext and AEAD-seals with 5B header as AAD.
; Inputs   : rdi = tls_record_ctx*
;            esi = u8 real_content_type (21/22/23)
;            rdx = const uint8_t* pt
;            rcx = size_t pt_len
;            r8  = uint8_t* out_buf
;            r9  = size_t out_cap
; Return   : rax = wire record length (5 + payload) or negative error
; Clobbered: r10, r11
; Stack    : 16 bytes for tail args
; ----------------------------------------------------------------------------
tls_record_seal:
    push qword 0            ; explicit_pad_len = 0
    push qword 0            ; use_explicit_pad = 0
    call _seal_core
    add rsp, 16
    ret

; ----------------------------------------------------------------------------
; tls_record_seal_padded(rdi=ctx, esi=ct, rdx=pt, rcx=pt_len, r8=pad_len, r9=out_buf)
; Purpose  : Seal a TLS 1.3 record with an explicit zero-padding length.
;            Caller guarantees out_buf has >= 5 + pt_len + 1 + pad_len + 16 bytes.
; Inputs   : rdi = tls_record_ctx*
;            esi = u8 real_content_type
;            rdx = const uint8_t* pt
;            rcx = size_t pt_len
;            r8  = size_t pad_len
;            r9  = uint8_t* out_buf
; Return   : rax = wire record length or negative error
; Clobbered: r10, r11
; Stack    : 16 bytes
; ----------------------------------------------------------------------------
tls_record_seal_padded:
    mov r10, r8             ; pad_len
    mov r8, r9              ; out_buf
    mov r9, TLS_REC_HDR_BYTES + TLS_REC_MAX_CIPHERTEXT
    push r10                ; explicit_pad_len
    push qword 1            ; use_explicit_pad = 1
    call _seal_core
    add rsp, 16
    ret

; ----------------------------------------------------------------------------
; tls_record_open(rdi=ctx, rsi=rec, rdx=rec_len, rcx=out_buf, r8=out_cap,
;                 r9=meta_out) -> rax = plaintext_len or negative error
; Purpose  : Validate and open (decrypt if epoch >= 1) a single complete TLS
;            wire record [rec .. rec + rec_len).
; Inputs   : rdi = tls_record_ctx*
;            rsi = const uint8_t* rec
;            rdx = size_t rec_len
;            rcx = uint8_t* out_buf
;            r8  = size_t out_cap
;            r9  = tls_record_meta* meta_out (nullable)
; Return   : rax = extracted plaintext length (>= 0) or negative error
;                  (AEGIS_ERR_AGAIN, AEGIS_ERR_RECORD_OVERFLOW,
;                   AEGIS_ERR_BAD_MAC, AEGIS_ERR_PROTOCOL, AEGIS_ERR_SEQ_LIMIT)
; Clobbered: r10, r11
; Stack    : 64 bytes local (hdr16 + nonce16 + clen/pad/ct + saved args)
; ----------------------------------------------------------------------------
tls_record_open:
    FN_PROLOGUE 64
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_inval
    test rcx, rcx
    jz .err_inval

    test qword [rdi + tls_record_ctx.flags], TLS_CTX_F_INITIALIZED
    jz .err_bad_state
    test qword [rdi + tls_record_ctx.flags], (TLS_CTX_F_CLOSED_RX | TLS_CTX_F_FATAL_ERR)
    jnz .err_closed

    mov r12, rdi            ; ctx
    mov r13, rsi            ; rec
    mov r14, rdx            ; rec_len
    mov r15, rcx            ; out_buf
    mov [rbp + 32], r8      ; out_cap
    mov [rbp + 40], r9      ; meta_out

    ; Parse 5-byte header into [rbp + 0]
    mov rdi, r13
    mov rsi, r14
    lea rdx, [rbp + 0]
    call tls_record_hdr_parse
    test rax, rax
    jns .hdr_ok
    cmp rax, AEGIS_ERR_RECORD_OVERFLOW
    jne .done
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.overflow_cnt]
    jmp .done

.hdr_ok:
    movzx ebx, word [rbp + 0 + tls_record_hdr.length]
    lea rax, [rbx + TLS_REC_HDR_BYTES]
    cmp r14, rax
    jb .err_again

    ; Check middlebox ChangeCipherSpec (0x14 0x03 0x03 0x00 0x01 0x01)
    movzx eax, byte [rbp + 0 + tls_record_hdr.content_type]
    cmp eax, TLS_CT_CHANGE_CIPHER_SPEC
    jne .not_ccs
    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_ALLOW_CCS
    jz .err_proto
    cmp ebx, TLS_REC_CCS_LEN
    jne .err_proto
    cmp byte [r13 + TLS_REC_HDR_BYTES], TLS_REC_CCS_BYTE
    jne .err_proto
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.ccs_skipped]
    mov r9, [rbp + 40]
    test r9, r9
    jz .ccs_ret
    mov byte [r9 + tls_record_meta.content_type], TLS_CT_CHANGE_CIPHER_SPEC
    mov byte [r9 + tls_record_meta.outer_type], TLS_CT_CHANGE_CIPHER_SPEC
    mov dword [r9 + tls_record_meta.epoch], 0
    mov qword [r9 + tls_record_meta.seq], 0
    mov qword [r9 + tls_record_meta.payload_len], 0
    mov qword [r9 + tls_record_meta.pad_len], 0
.ccs_ret:
    xor eax, eax
    FN_EPILOGUE 64

.not_ccs:
    mov eax, [r12 + tls_record_ctx.rx + tls_epoch_state.active + aegis_key_material.cipher_id]
    cmp eax, AEGIS_CIPHER_NONE
    jne .encrypted

    ; ---- Epoch 0: Plaintext record ----
    xor edx, edx
    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_STRICT_LEGACY_VER
    setnz dl
    lea rdi, [rbp + 0]
    xor esi, esi            ; is_encrypted = 0
    call tls_record_hdr_validate
    test rax, rax
    js .done

    cmp [rbp + 32], rbx
    jb .err_nomem

    test rbx, rbx
    jz .plain_meta
    mov rdi, r15
    lea rsi, [r13 + TLS_REC_HDR_BYTES]
    mov rdx, rbx
    call aegis_memcpy

.plain_meta:
    inc qword [r12 + tls_record_ctx.rx + tls_epoch_state.total_records]
    add [r12 + tls_record_ctx.rx + tls_epoch_state.total_bytes], rbx
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.rx_records]
    add [r12 + tls_record_ctx.stats + tls_record_stats.rx_bytes], rbx

    mov r9, [rbp + 40]
    test r9, r9
    jz .plain_ret
    mov al, [rbp + 0 + tls_record_hdr.content_type]
    mov [r9 + tls_record_meta.content_type], al
    mov [r9 + tls_record_meta.outer_type], al
    mov dword [r9 + tls_record_meta.epoch], 0
    mov qword [r9 + tls_record_meta.seq], 0
    mov [r9 + tls_record_meta.payload_len], rbx
    mov qword [r9 + tls_record_meta.pad_len], 0
.plain_ret:
    mov rax, rbx
    FN_EPILOGUE 64

.encrypted:
    ; Optional unencrypted alert in early handshake if TLS_CTX_F_ALLOW_PLAIN_ALERT
    movzx eax, byte [rbp + 0 + tls_record_hdr.content_type]
    cmp eax, TLS_CT_ALERT
    jne .chk_enc_hdr
    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_ALLOW_PLAIN_ALERT
    jz .err_proto
    cmp ebx, TLS_REC_ALERT_LEN
    jne .err_proto
    cmp qword [rbp + 32], TLS_REC_ALERT_LEN
    jb .err_nomem
    mov ax, [r13 + TLS_REC_HDR_BYTES]
    mov [r15], ax
    mov r9, [rbp + 40]
    test r9, r9
    jz .plain_al_ret
    mov byte [r9 + tls_record_meta.content_type], TLS_CT_ALERT
    mov byte [r9 + tls_record_meta.outer_type], TLS_CT_ALERT
    mov [r9 + tls_record_meta.alert_level], al
    mov cl, [r13 + TLS_REC_HDR_BYTES + 1]
    mov [r9 + tls_record_meta.alert_desc], cl
    mov eax, [r12 + tls_record_ctx.rx + tls_epoch_state.active + aegis_key_material.epoch]
    mov [r9 + tls_record_meta.epoch], eax
    mov qword [r9 + tls_record_meta.payload_len], TLS_REC_ALERT_LEN
    mov qword [r9 + tls_record_meta.pad_len], 0
.plain_al_ret:
    mov rax, TLS_REC_ALERT_LEN
    FN_EPILOGUE 64

.chk_enc_hdr:
    xor edx, edx
    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_STRICT_LEGACY_VER
    setnz dl
    lea rdi, [rbp + 0]
    mov esi, 1              ; is_encrypted = 1
    call tls_record_hdr_validate
    test rax, rax
    js .done

    mov rax, [r12 + tls_record_ctx.aead_vtbl]
    test rax, rax
    jz .err_bad_state
    mov rax, [rax + aegis_aead_vtable.open]
    test rax, rax
    jz .err_bad_state
    mov [rbp + 48], rax     ; save aead.open fn

    ; Check RX sequence availability
    lea rdi, [r12 + tls_record_ctx.rx + tls_epoch_state.active]
    call tls_seq_check_available
    test rax, rax
    js .done

    ; Save current seq for meta_out
    mov rax, [r12 + tls_record_ctx.rx + tls_epoch_state.active + aegis_key_material.seq]
    mov [rbp + 56], rax

    ; Build 12-byte nonce at [rbp + 16]
    lea rdi, [r12 + tls_record_ctx.rx + tls_epoch_state.active]
    lea rsi, [rbp + 16]
    call tls_nonce_build_from_km
    test rax, rax
    js .scrub_nonce

    ; ct_len = hdr.length - 16
    sub rbx, TLS_REC_TAG_LEN

    ; Call aead_vtbl.open(km, nonce12, rec, 5, rec+5, ct_len, rec+5+ct_len, scratch_rx)
    lea rdi, [r12 + tls_record_ctx.rx + tls_epoch_state.active]
    lea rsi, [rbp + 16]
    mov rdx, r13
    mov rcx, TLS_REC_HDR_BYTES
    lea r8, [r13 + TLS_REC_HDR_BYTES]
    mov r9, rbx
    lea r10, [r12 + tls_record_ctx.scratch_rx]      ; pt_out
    lea r11, [r13 + TLS_REC_HDR_BYTES + rbx]        ; tag16
    push r10
    push r11
    mov rax, [rbp + 48]
    call rax
    add rsp, 16
    test rax, rax
    jns .decrypt_ok

    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.bad_mac_cnt]
    mov r14, AEGIS_ERR_BAD_MAC
    jmp .scrub_all

.decrypt_ok:
    ; Parse TLSInnerPlaintext in scratch_rx[0..rbx)
    ; Reuse [rbp + 16] for clen, [rbp + 24] for pad_len, [rbp + 48] for inner_ct
    lea rdi, [r12 + tls_record_ctx.scratch_rx]
    mov rsi, rbx
    lea rdx, [rbp + 16]
    lea rcx, [rbp + 48]
    lea r8, [rbp + 24]
    call tls_inner_parse
    test rax, rax
    js .scrub_rax

    mov r13, [rbp + 16]     ; clen
    cmp [rbp + 32], r13     ; out_cap >= clen ?
    jb .err_nomem_scrub

    test r13, r13
    jz .adv_seq
    mov rdi, r15
    lea rsi, [r12 + tls_record_ctx.scratch_rx]
    mov rdx, r13
    call aegis_memcpy

.adv_seq:
    lea rdi, [r12 + tls_record_ctx.rx + tls_epoch_state.active]
    call tls_seq_advance
    test rax, rax
    js .scrub_rax

    ; Update stats
    inc qword [r12 + tls_record_ctx.rx + tls_epoch_state.total_records]
    add [r12 + tls_record_ctx.rx + tls_epoch_state.total_bytes], r13
    add [r12 + tls_record_ctx.rx + tls_epoch_state.active + aegis_key_material.bytes_used], r13
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.rx_records]
    add [r12 + tls_record_ctx.stats + tls_record_stats.rx_bytes], r13

    mov r9, [rbp + 40]      ; meta_out
    test r9, r9
    jz .scrub_ok

    mov al, [rbp + 48]      ; inner_ct
    mov [r9 + tls_record_meta.content_type], al
    mov cl, [rbp + 0 + tls_record_hdr.content_type]
    mov [r9 + tls_record_meta.outer_type], cl
    mov ecx, [r12 + tls_record_ctx.rx + tls_epoch_state.active + aegis_key_material.epoch]
    mov [r9 + tls_record_meta.epoch], ecx
    mov rcx, [rbp + 56]
    mov [r9 + tls_record_meta.seq], rcx
    mov [r9 + tls_record_meta.payload_len], r13
    mov rcx, [rbp + 24]
    mov [r9 + tls_record_meta.pad_len], rcx
    cmp al, TLS_CT_ALERT
    jne .scrub_ok
    cmp r13, TLS_REC_ALERT_LEN
    jne .scrub_ok
    mov al, [r15 + 0]
    mov cl, [r15 + 1]
    mov [r9 + tls_record_meta.alert_level], al
    mov [r9 + tls_record_meta.alert_desc], cl

.scrub_ok:
    lea rdi, [rbp + 16]
    mov rsi, 16
    call aegis_zeroize
    lea rdi, [r12 + tls_record_ctx.scratch_rx]
    mov rsi, rbx
    call aegis_zeroize
    mov rax, r13
    FN_EPILOGUE 64

.err_nomem_scrub:
    mov r14, AEGIS_ERR_NOMEM
    jmp .scrub_all
.scrub_rax:
    mov r14, rax
.scrub_all:
    lea rdi, [r12 + tls_record_ctx.scratch_rx]
    mov rsi, rbx
    call aegis_zeroize
    mov rax, r14
.scrub_nonce:
    mov r14, rax
    lea rdi, [rbp + 16]
    mov rsi, 16
    call aegis_zeroize
    mov rax, r14
.done:
    FN_EPILOGUE 64
.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 64
.err_bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 64
.err_closed:
    mov rax, AEGIS_ERR_CLOSED
    FN_EPILOGUE 64
.err_again:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 64
.err_proto:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 64
.err_nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 64

; ----------------------------------------------------------------------------
; tls_record_open_ring(rdi=ctx, rsi=ring, rdx=out_buf, rcx=out_cap, r8=meta_out)
; Purpose  : Pull and open the next complete TLS record from an aegis_ring,
;            automatically skipping TLS 1.3 middlebox ChangeCipherSpec records
;            when TLS_CTX_F_ALLOW_CCS is set (up to ctx.max_ccs).
; Inputs   : rdi = tls_record_ctx*
;            rsi = aegis_ring*
;            rdx = uint8_t* out_buf
;            rcx = size_t out_cap
;            r8  = tls_record_meta* meta_out (nullable)
; Return   : rax = plaintext_len (>= 0) or negative error (AEGIS_ERR_AGAIN, etc.)
; Clobbered: r9, r10, r11
; Stack    : 32 bytes local + 16656 bytes probed wire-record buffer
; ----------------------------------------------------------------------------
tls_record_open_ring:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_inval
    test rdx, rdx
    jz .err_inval

    mov r12, rdi            ; ctx
    mov r13, rsi            ; ring
    mov r14, rdx            ; out_buf
    mov r15, rcx            ; out_cap
    mov [rbp + 16], r8      ; meta_out

    ; Probe stack in 4KB steps before allocating 16656-byte wire buffer (Win64 guard)
    mov rcx, 4
.probe:
    sub rsp, 4096
    test [rsp], eax
    dec rcx
    jnz .probe
    sub rsp, 272            ; 4*4096 + 272 = 16656 (16-byte aligned)

.next_record:
    lea rdi, [r12 + tls_record_ctx.rx_acc]
    mov rsi, r13
    mov rdx, rsp            ; wire_buf
    mov rcx, TLS_REC_HDR_BYTES + TLS_REC_MAX_CIPHERTEXT
    lea r8, [rbp + 0]       ; tls_record_hdr
    call tls_record_ring_pull_frame
    test rax, rax
    js .cleanup
    mov rbx, rax            ; wire_len

    ; Check for middlebox CCS skip
    movzx eax, byte [rbp + 0 + tls_record_hdr.content_type]
    cmp eax, TLS_CT_CHANGE_CIPHER_SPEC
    jne .open_it

    test qword [r12 + tls_record_ctx.flags], TLS_CTX_F_ALLOW_CCS
    jz .err_proto
    cmp word [rbp + 0 + tls_record_hdr.length], TLS_REC_CCS_LEN
    jne .err_proto
    cmp byte [rsp + TLS_REC_HDR_BYTES], TLS_REC_CCS_BYTE
    jne .err_proto

    mov eax, [r12 + tls_record_ctx.rx_acc + tls_stream_acc.ccs_streak]
    cmp eax, [r12 + tls_record_ctx.max_ccs]
    jae .err_proto
    inc dword [r12 + tls_record_ctx.rx_acc + tls_stream_acc.ccs_streak]
    inc qword [r12 + tls_record_ctx.stats + tls_record_stats.ccs_skipped]
    jmp .next_record

.open_it:
    mov dword [r12 + tls_record_ctx.rx_acc + tls_stream_acc.ccs_streak], 0
    mov rdi, r12
    mov rsi, rsp
    mov rdx, rbx
    mov rcx, r14
    mov r8, r15
    mov r9, [rbp + 16]
    call tls_record_open

.cleanup:
    add rsp, 16656
    FN_EPILOGUE 32
.err_proto:
    mov rax, AEGIS_ERR_PROTOCOL
    add rsp, 16656
    FN_EPILOGUE 32
.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 32

; ----------------------------------------------------------------------------
; tls_record_seal_ring(rdi=ctx, esi=ct, rdx=pt, rcx=pt_len, r8=ring) -> rax
; Purpose  : Seal a TLS record and atomically write it into an aegis_ring.
; Inputs   : rdi = tls_record_ctx*
;            esi = u8 real_content_type
;            rdx = const uint8_t* pt
;            rcx = size_t pt_len
;            r8  = aegis_ring*
; Return   : rax = wire bytes written to ring or negative error
; Clobbered: r9, r10, r11
; Stack    : 16 bytes local + 16656 bytes probed wire buffer
; ----------------------------------------------------------------------------
tls_record_seal_ring:
    FN_PROLOGUE 16
    test r8, r8
    jz .err_inval
    mov r12, r8             ; ring

    mov r9, 4
.probe:
    sub rsp, 4096
    test [rsp], eax
    dec r9
    jnz .probe
    sub rsp, 272

    mov r8, rsp
    mov r9, TLS_REC_HDR_BYTES + TLS_REC_MAX_CIPHERTEXT
    call tls_record_seal
    test rax, rax
    js .cleanup
    mov r13, rax            ; wire_len

    mov rdi, r12
    call aegis_ring_avail_write
    cmp rax, r13
    jb .err_bp

    mov rdi, r12
    mov rsi, rsp
    mov rdx, r13
    call aegis_ring_write
    cmp rax, r13
    jne .err_io
    jmp .cleanup

.err_bp:
    mov rax, AEGIS_ERR_BACKPRESSURE
    jmp .cleanup
.err_io:
    mov rax, AEGIS_ERR_IO
.cleanup:
    add rsp, 16656
    FN_EPILOGUE 16
.err_inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ----------------------------------------------------------------------------
; tls_record_build_key_update(edi=req, rsi=out_buf, rdx=out_cap) -> rax = 5 or err
; Purpose  : Build a 5-byte RFC 8446 §4.6.3 KeyUpdate handshake message:
;            [0x18, 0x00, 0x00, 0x01, req].
; Inputs   : edi = TLS_KEY_UPDATE_NOT_REQUESTED (0) or TLS_KEY_UPDATE_REQUESTED (1)
;            rsi = uint8_t* out_buf
;            rdx = size_t out_cap
; Return   : rax = 5 or AEGIS_ERR_INVAL / AEGIS_ERR_NOMEM
; Clobbered: none
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_build_key_update:
    test rsi, rsi
    jz .inval
    cmp edi, TLS_KEY_UPDATE_REQUESTED
    ja .inval
    cmp rdx, 5
    jb .nomem
    mov byte [rsi + 0], 0x18            ; HandshakeType.key_update (24)
    mov byte [rsi + 1], 0x00
    mov byte [rsi + 2], 0x00
    mov byte [rsi + 3], 0x01
    mov [rsi + 4], dil
    mov rax, 5
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    ret

; ----------------------------------------------------------------------------
; tls_record_parse_key_update(rdi=buf, rsi=len, rdx=out_req) -> rax = AEGIS_OK or err
; Purpose  : Parse and validate a 5-byte RFC 8446 §4.6.3 KeyUpdate message.
; Inputs   : rdi = const uint8_t* buf
;            rsi = size_t len
;            rdx = uint8_t* out_req (nullable)
; Return   : rax = AEGIS_OK or AEGIS_ERR_INVAL / AEGIS_ERR_PROTOCOL
; Clobbered: rcx
; Stack    : 0 bytes
; ----------------------------------------------------------------------------
tls_record_parse_key_update:
    test rdi, rdi
    jz .inval
    cmp rsi, 5
    jne .proto
    cmp byte [rdi + 0], 0x18
    jne .proto
    cmp byte [rdi + 1], 0x00
    jne .proto
    cmp byte [rdi + 2], 0x00
    jne .proto
    cmp byte [rdi + 3], 0x01
    jne .proto
    movzx eax, byte [rdi + 4]
    cmp eax, TLS_KEY_UPDATE_REQUESTED
    ja .proto
    test rdx, rdx
    jz .ok
    mov [rdx], al
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret
