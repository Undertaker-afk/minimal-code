; ============================================================================
; src/crypto_aead/aead_dispatch.asm — Unified AEAD Dispatch & TLS 1.3 Context
; ============================================================================
; Implements the vtable-exported AEAD entrypoints and reusable context API:
;   - aegis_aead_seal            : Cipher-agnostic AEAD seal (via key_mat)
;   - aegis_aead_open            : Cipher-agnostic AEAD open (via key_mat)
;   - aegis_aead_build_tls13_nonce : RFC 8446 §5.3 per-record nonce derivation
;   - aegis_aead_ctx_init        : Pre-expand AES-128/GHASH or ChaCha key state
;   - aegis_aead_ctx_seal        : Fast AEAD seal using cached subkey state
;   - aegis_aead_ctx_open        : Fast AEAD open using cached subkey state
;   - aegis_aead_ctx_zeroize     : Zeroize aegis_aead_ctx
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

extern crypto_aead_validate_key_material
extern chacha20_poly1305_seal
extern chacha20_poly1305_open
extern aes128_expand_key
extern aes128_encrypt_block
extern aes128_inc32
extern aes128_ctr_xor
extern gf128_precompute_4bit
extern ghash_compute
extern aes128_gcm_seal
extern aes128_gcm_open

section .rodata
    align 16
_dispatch_zero16:
    times 16 db 0

section .text
global aegis_aead_seal
global aegis_aead_open
global aegis_aead_build_tls13_nonce
global aegis_aead_ctx_init
global aegis_aead_ctx_seal
global aegis_aead_ctx_open
global aegis_aead_ctx_zeroize

; ============================================================================
; aegis_aead_seal(rdi=key_mat*, rsi=nonce12*, rdx=aad*, rcx=aad_len,
;                 r8=pt*, r9=pt_len, [rsp+8]=ct_out*, [rsp+16]=tag16_out*)
; ----------------------------------------------------------------------------
; Purpose   : Unified AEAD authenticated encryption dispatching on
;             key_mat->cipher_id (ChaCha20-Poly1305 or AES-128-GCM).
; Inputs    : rdi = const aegis_key_material* key_mat
;             rsi = const uint8_t nonce[12]
;             rdx = const uint8_t* aad (nullable iff aad_len == 0)
;             rcx = size_t aad_len
;             r8  = const uint8_t* pt (nullable iff pt_len == 0)
;             r9  = size_t pt_len
;             arg6 = uint8_t* ct_out (nullable iff pt_len == 0)
;             arg7 = uint8_t* tag16_out (16 bytes)
; Return    : rax = AEGIS_OK or negative AEGIS_ERR_*.
; Stack     : FN_PROLOGUE 0. arg6=[rbp+64], arg7=[rbp+72].
; ============================================================================
aegis_aead_seal:
    FN_PROLOGUE 0
    mov r12, rdi                    ; key_mat*
    mov r13, rsi                    ; nonce12*
    mov r14, rdx                    ; aad*
    mov r15, rcx                    ; aad_len
    mov rbx, r8                     ; pt*
    push r9                         ; save pt_len
    sub rsp, 8                      ; keep 16B alignment

    ; Validate key_mat (cipher_id + seq_limit)
    mov rdi, r12
    call crypto_aead_validate_key_material
    test rax, rax
    jnz .err_pop

    test r13, r13
    jz .inval_pop

    add rsp, 8
    pop r9                          ; restore pt_len

    mov eax, [r12 + aegis_key_material.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .do_chacha
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .do_aesgcm
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 0

.do_chacha:
    lea rdi, [r12 + aegis_key_material.key]
    mov rsi, r13                    ; nonce12
    mov rdx, r14                    ; aad
    mov rcx, r15                    ; aad_len
    mov r8, rbx                     ; pt
    ; r9 = pt_len
    sub rsp, 16                     ; 2 stack args (16B aligned)
    mov rax, [rbp + 64]             ; ct_out
    mov [rsp + 0], rax
    mov rax, [rbp + 72]             ; tag16_out
    mov [rsp + 8], rax
    call chacha20_poly1305_seal
    add rsp, 16
    FN_EPILOGUE 0

.do_aesgcm:
    lea rdi, [r12 + aegis_key_material.key]
    mov rsi, r13                    ; iv12
    mov rdx, GCM_IV_DEFAULT_LEN     ; iv_len = 12
    mov rcx, r14                    ; aad
    mov r8, r15                     ; aad_len
    mov r10, r9                     ; pt_len
    mov r9, rbx                     ; pt
    sub rsp, 32                     ; 3 stack args + 8B pad for 16B alignment
    mov [rsp + 0], r10              ; pt_len
    mov rax, [rbp + 64]             ; ct_out
    mov [rsp + 8], rax
    mov rax, [rbp + 72]             ; tag16_out
    mov [rsp + 16], rax
    call aes128_gcm_seal
    add rsp, 32
    FN_EPILOGUE 0

.inval_pop:
    mov rax, AEGIS_ERR_INVAL
.err_pop:
    add rsp, 16
    FN_EPILOGUE 0

; ============================================================================
; aegis_aead_open(rdi=key_mat*, rsi=nonce12*, rdx=aad*, rcx=aad_len,
;                 r8=ct*, r9=ct_len, [rsp+8]=tag16*, [rsp+16]=pt_out*)
; ----------------------------------------------------------------------------
; Purpose   : Unified AEAD authenticated decryption dispatching on
;             key_mat->cipher_id. Zeroizes `pt_out` on MAC failure.
; Return    : rax = AEGIS_OK, AEGIS_ERR_BAD_MAC, or negative AEGIS_ERR_*.
; Stack     : FN_PROLOGUE 0. arg6=[rbp+64], arg7=[rbp+72].
; ============================================================================
aegis_aead_open:
    FN_PROLOGUE 0
    mov r12, rdi                    ; key_mat*
    mov r13, rsi                    ; nonce12*
    mov r14, rdx                    ; aad*
    mov r15, rcx                    ; aad_len
    mov rbx, r8                     ; ct*
    push r9                         ; save ct_len
    sub rsp, 8

    mov rdi, r12
    call crypto_aead_validate_key_material
    test rax, rax
    jnz .err_pop

    test r13, r13
    jz .inval_pop

    add rsp, 8
    pop r9                          ; ct_len

    mov eax, [r12 + aegis_key_material.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .do_chacha
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .do_aesgcm
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 0

.do_chacha:
    lea rdi, [r12 + aegis_key_material.key]
    mov rsi, r13                    ; nonce12
    mov rdx, r14                    ; aad
    mov rcx, r15                    ; aad_len
    mov r8, rbx                     ; ct
    ; r9 = ct_len
    sub rsp, 16
    mov rax, [rbp + 64]             ; tag16
    mov [rsp + 0], rax
    mov rax, [rbp + 72]             ; pt_out
    mov [rsp + 8], rax
    call chacha20_poly1305_open
    add rsp, 16
    FN_EPILOGUE 0

.do_aesgcm:
    lea rdi, [r12 + aegis_key_material.key]
    mov rsi, r13                    ; iv12
    mov rdx, GCM_IV_DEFAULT_LEN     ; iv_len = 12
    mov rcx, r14                    ; aad
    mov r8, r15                     ; aad_len
    mov r10, r9                     ; ct_len
    mov r9, rbx                     ; ct
    sub rsp, 32
    mov [rsp + 0], r10              ; ct_len
    mov rax, [rbp + 64]             ; tag16
    mov [rsp + 8], rax
    mov rax, [rbp + 72]             ; pt_out
    mov [rsp + 16], rax
    call aes128_gcm_open
    add rsp, 32
    FN_EPILOGUE 0

.inval_pop:
    mov rax, AEGIS_ERR_INVAL
.err_pop:
    add rsp, 16
    FN_EPILOGUE 0

; ============================================================================
; aegis_aead_build_tls13_nonce(rdi=static_iv12*, rsi=seq, rdx=nonce12_out*)
; ----------------------------------------------------------------------------
; Purpose   : Derive TLS 1.3 per-record AEAD nonce per RFC 8446 §5.3:
;             nonce = static_iv12 XOR (0x00000000 || be64(seq)).
; Inputs    : rdi = const uint8_t static_iv[12]
;             rsi = uint64_t seq
;             rdx = uint8_t nonce_out[12] (may alias static_iv12)
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx.
; Stack     : Leaf function, no frame.
; ============================================================================
aegis_aead_build_tls13_nonce:
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov eax, [rdi + 0]
    mov [rdx + 0], eax
    mov rcx, [rdi + 4]
    bswap rsi
    xor rcx, rsi
    mov [rdx + 4], rcx
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; Cached state layout inside aegis_aead_ctx.state_mem (696 bytes):
;   For AES-128-GCM:
;     +0   : aegis_aes128_ctx (192 bytes)
;     +192 : h_subkey (16 bytes)
;     +208 : h_table (256 bytes)
;     Total = 464 bytes <= 696 bytes.
; ============================================================================
%define AEAD_CTX_GCM_AES_OFF    (aegis_aead_ctx.state_mem + 0)
%define AEAD_CTX_GCM_H_OFF      (aegis_aead_ctx.state_mem + 192)
%define AEAD_CTX_GCM_HTBL_OFF   (aegis_aead_ctx.state_mem + 208)

; ============================================================================
; aegis_aead_ctx_init(rdi=ctx*, rsi=key_mat*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Initialize a reusable aegis_aead_ctx from aegis_key_material,
;             pre-expanding AES-128 round keys and Shoup 4-bit GHASH table.
; Inputs    : rdi = aegis_aead_ctx* ctx (768 bytes)
;             rsi = const aegis_key_material* key_mat
; Return    : rax = AEGIS_OK or negative AEGIS_ERR_*.
; ============================================================================
aegis_aead_ctx_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; key_mat*

    mov rdi, r13
    call crypto_aead_validate_key_material
    test rax, rax
    jnz .done

    mov rdi, r12
    mov rsi, AEGIS_AEAD_CTX_SIZE
    call aegis_zeroize

    mov eax, [r13 + aegis_key_material.cipher_id]
    mov [r12 + aegis_aead_ctx.cipher_id], eax

    lea rdi, [r12 + aegis_aead_ctx.key]
    lea rsi, [r13 + aegis_key_material.key]
    mov rdx, AEAD_MAX_KEY_LEN
    call aegis_memcpy

    lea rdi, [r12 + aegis_aead_ctx.iv]
    lea rsi, [r13 + aegis_key_material.iv]
    mov rdx, TLS_IV_LEN
    call aegis_memcpy

    mov rax, [r13 + aegis_key_material.seq]
    mov [r12 + aegis_aead_ctx.seq], rax
    mov rax, [r13 + aegis_key_material.seq_limit]
    mov [r12 + aegis_aead_ctx.seq_limit], rax

    mov eax, [r12 + aegis_aead_ctx.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .init_ok
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    jne .unsupported

    ; Pre-expand AES-128 key + compute H + build 4-bit Shoup table
    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    lea rsi, [r12 + aegis_aead_ctx.key]
    call aes128_expand_key
    test rax, rax
    jnz .fail_scrub

    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    lea rsi, [rel _dispatch_zero16]
    lea rdx, [r12 + AEAD_CTX_GCM_H_OFF]
    call aes128_encrypt_block
    test rax, rax
    jnz .fail_scrub

    lea rdi, [r12 + AEAD_CTX_GCM_H_OFF]
    lea rsi, [r12 + AEAD_CTX_GCM_HTBL_OFF]
    call gf128_precompute_4bit
    test rax, rax
    jnz .fail_scrub

.init_ok:
    mov dword [r12 + aegis_aead_ctx.flags], AEAD_FLAG_INITIALIZED
    xor eax, eax
.done:
    FN_EPILOGUE 0

.unsupported:
    mov rax, AEGIS_ERR_UNSUPPORTED
.fail_scrub:
    push rax
    sub rsp, 8
    mov rdi, r12
    mov rsi, AEGIS_AEAD_CTX_SIZE
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; aegis_aead_ctx_seal(rdi=ctx*, rsi=nonce12*, rdx=aad*, rcx=aad_len,
;                     r8=pt*, r9=pt_len, [rsp+8]=ct_out*, [rsp+16]=tag16_out*)
; ----------------------------------------------------------------------------
; Purpose   : Seal using a pre-initialized aegis_aead_ctx (avoids re-expanding
;             AES-128 keys or recomputing H table per packet).
; Stack     : FN_PROLOGUE 48 ([rbp+0..15]=J0, [rbp+16..31]=ek0, [rbp+32..47]=ghash).
;             arg6 (ct_out) = [rbp + 112], arg7 (tag16_out) = [rbp + 120].
; ============================================================================
aegis_aead_ctx_seal:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov eax, [rdi + aegis_aead_ctx.flags]
    test eax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    mov rax, [rbp + 120]            ; tag16_out
    test rax, rax
    jz .inval
    test rcx, rcx
    jz .chk_pt
    test rdx, rdx
    jz .inval
.chk_pt:
    test r9, r9
    jz .args_ok
    test r8, r8
    jz .inval
    mov rax, [rbp + 112]            ; ct_out
    test rax, rax
    jz .inval

.args_ok:
    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; nonce12*
    mov r14, rdx                    ; aad*
    mov r15, rcx                    ; aad_len
    mov rbx, r8                     ; pt*

    mov eax, [r12 + aegis_aead_ctx.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .chacha
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .aesgcm
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 48

.chacha:
    lea rdi, [r12 + aegis_aead_ctx.key]
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, rbx
    sub rsp, 16
    mov rax, [rbp + 112]
    mov [rsp + 0], rax
    mov rax, [rbp + 120]
    mov [rsp + 8], rax
    call chacha20_poly1305_seal
    add rsp, 16
    FN_EPILOGUE 48

.aesgcm:
    ; Save pt_len at [rbp + 32]
    mov [rbp + 32], r9

    ; Build J0 = nonce12 || 0x00000001 at [rbp + 0..15]
    mov rax, [r13 + 0]
    mov [rbp + 0], rax
    mov eax, [r13 + 8]
    mov [rbp + 8], eax
    mov dword [rbp + 12], 0x01000000

    ; ek0 = AES_K(J0) at [rbp + 16..31]
    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    mov rsi, rbp
    lea rdx, [rbp + 16]
    call aes128_encrypt_block

    ; ICB = inc32(J0) at [rbp + 0..15]
    mov rdi, rbp
    call aes128_inc32

    ; GCTR(ICB, pt, ct_out, pt_len)
    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    mov rsi, rbp
    mov rdx, rbx                    ; pt
    mov rcx, [rbp + 112]            ; ct_out
    mov r8, [rbp + 32]              ; pt_len
    call aes128_ctr_xor
    test rax, rax
    jnz .scrub_ret

    ; GHASH(AAD, ct_out) -> [rbp + 0..15]
    lea rdi, [r12 + AEAD_CTX_GCM_HTBL_OFF]
    mov rsi, r14                    ; aad
    mov rdx, r15                    ; aad_len
    mov rcx, [rbp + 112]            ; ct_out
    mov r8, [rbp + 32]              ; pt_len
    mov r9, rbp
    call ghash_compute
    test rax, rax
    jnz .scrub_ret

    ; tag = ghash ^ ek0
    mov rdx, [rbp + 120]            ; tag16_out
    mov rax, [rbp + 0]
    xor rax, [rbp + 16]
    mov [rdx + 0], rax
    mov rax, [rbp + 8]
    xor rax, [rbp + 24]
    mov [rdx + 8], rax
    xor eax, eax

.scrub_ret:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 48
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 48

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 48
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 48

; ============================================================================
; aegis_aead_ctx_open(rdi=ctx*, rsi=nonce12*, rdx=aad*, rcx=aad_len,
;                     r8=ct*, r9=ct_len, [rsp+8]=tag16*, [rsp+16]=pt_out*)
; ----------------------------------------------------------------------------
; Purpose   : Open using a pre-initialized aegis_aead_ctx. Zeroizes `pt_out`
;             on MAC failure before returning AEGIS_ERR_BAD_MAC.
; Stack     : FN_PROLOGUE 48. arg6=[rbp+112], arg7=[rbp+120].
; ============================================================================
aegis_aead_ctx_open:
    FN_PROLOGUE 48
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    mov eax, [rdi + aegis_aead_ctx.flags]
    test eax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    mov rax, [rbp + 112]            ; tag16
    test rax, rax
    jz .inval
    test rcx, rcx
    jz .chk_ct
    test rdx, rdx
    jz .inval
.chk_ct:
    test r9, r9
    jz .args_ok
    test r8, r8
    jz .inval
    mov rax, [rbp + 120]            ; pt_out
    test rax, rax
    jz .inval

.args_ok:
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbx, r8

    mov eax, [r12 + aegis_aead_ctx.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .chacha
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .aesgcm
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 48

.chacha:
    lea rdi, [r12 + aegis_aead_ctx.key]
    mov rsi, r13
    mov rdx, r14
    mov rcx, r15
    mov r8, rbx
    sub rsp, 16
    mov rax, [rbp + 112]
    mov [rsp + 0], rax
    mov rax, [rbp + 120]
    mov [rsp + 8], rax
    call chacha20_poly1305_open
    add rsp, 16
    FN_EPILOGUE 48

.aesgcm:
    mov [rbp + 32], r9              ; ct_len

    ; J0 = nonce12 || 0x00000001
    mov rax, [r13 + 0]
    mov [rbp + 0], rax
    mov eax, [r13 + 8]
    mov [rbp + 8], eax
    mov dword [rbp + 12], 0x01000000

    ; ek0 = AES_K(J0) -> [rbp + 16..31]
    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    mov rsi, rbp
    lea rdx, [rbp + 16]
    call aes128_encrypt_block

    ; Compute expected tag via GHASH(AAD, CT) ^ ek0 -> [rbp + 16..31]
    ; Save J0 -> inc32(J0) first
    mov rdi, rbp
    call aes128_inc32               ; [rbp+0..15] now holds ICB = inc32(J0)

    lea rdi, [r12 + AEAD_CTX_GCM_HTBL_OFF]
    mov rsi, r14                    ; aad
    mov rdx, r15                    ; aad_len
    mov rcx, rbx                    ; ct
    mov r8, [rbp + 32]              ; ct_len
    push r8
    sub rsp, 8                      ; 16B aligned
    lea r9, [rbp + 32]              ; [rbp + 32..47] = ghash_out (16B)
    call ghash_compute
    add rsp, 8
    pop r8                          ; r8 = ct_len
    test rax, rax
    jnz .scrub_ret

    ; expected_tag = ghash_out ^ ek0 -> [rbp + 16..31]
    mov rax, [rbp + 32]
    xor [rbp + 16], rax
    mov rax, [rbp + 40]
    xor [rbp + 24], rax

    ; Constant-time compare expected_tag vs caller tag16
    push r8
    sub rsp, 8
    lea rdi, [rbp + 16]
    mov rsi, [rbp + 112]
    mov rdx, GCM_TAG_LEN
    call aegis_consttime_eq
    add rsp, 8
    pop r8                          ; ct_len
    cmp rax, 1
    jne .bad_mac

    ; Decrypt CT -> PT via GCTR
    lea rdi, [r12 + AEAD_CTX_GCM_AES_OFF]
    mov rsi, rbp                    ; ICB = inc32(J0)
    mov rdx, rbx                    ; ct
    mov rcx, [rbp + 120]            ; pt_out
    ; r8 = ct_len
    call aes128_ctr_xor
    jmp .scrub_ret

.bad_mac:
    mov rdi, [rbp + 120]
    mov rsi, r8
    test rdi, rdi
    jz .ret_bad_mac
    test rsi, rsi
    jz .ret_bad_mac
    call aegis_zeroize
.ret_bad_mac:
    mov rax, AEGIS_ERR_BAD_MAC

.scrub_ret:
    push rax
    sub rsp, 8
    mov rdi, rbp
    mov rsi, 48
    call aegis_zeroize
    add rsp, 8
    pop rax
    FN_EPILOGUE 48

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 48
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 48

; ============================================================================
; aegis_aead_ctx_zeroize(rdi=ctx*) -> rax = status
; ============================================================================
aegis_aead_ctx_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_AEAD_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
