; ============================================================================
; src/crypto_aead/info.asm — AegisWS Module `crypto_aead` Metadata & Helpers
; ============================================================================
; MODULE OVERVIEW:
;   Authenticated Encryption with Associated Data (AEAD) cipher suites for
;   AegisWS TLS 1.3 and on-the-fly re-encryption, implemented in pure
;   baseline x86-64 + SSE2 NASM (no AVX, AVX2, SSSE3, AES-NI, or PCLMULQDQ).
;
; FILE MAP:
;   - crypto_aead.inc   : Constants, flags, and struct definitions:
;                           * aegis_chacha_ctx  (208 bytes)
;                           * aegis_poly_ctx    (128 bytes)
;                           * aegis_aes128_ctx  (192 bytes)
;                           * aegis_aes_gcm_ctx (608 bytes)
;                           * aegis_aead_ctx    (768 bytes)
;   - info.asm          : Component descriptor, vtable registration, cipher
;                         parameter queries, and aegis_key_material helpers.
;   - chacha20.asm      : RFC 8439 ChaCha20 block (scalar + SSE2 4-lane) and
;                         streaming XOR with 32-bit block counter overflow
;                         detection and unaligned tail handling.
;   - poly1305.asm      : RFC 8439 Poly1305 streaming MAC (3x64-bit limbs mod
;                         2^130 - 5, branchless canonical reduction) plus
;                         chacha20_poly1305_seal / chacha20_poly1305_open.
;   - aes128.asm        : Software FIPS 197 AES-128 key expansion, T-table fast
;                         encryption, algebraic constant-time GF(2^8) block
;                         encryption, and NIST SP 800-38D GCTR (inc32).
;   - aes128_gcm.asm    : NIST SP 800-38D GF(2^128) GHASH (1-bit CT & 4-bit
;                         masked Shoup), J0 derivation for 12B and non-12B IVs,
;                         streaming GCM, and aes128_gcm_seal / aes128_gcm_open.
;   - aead_dispatch.asm : Unified vtable entrypoints aegis_aead_seal /
;                         aegis_aead_open, TLS 1.3 nonce derivation, and
;                         reusable aegis_aead_ctx lifecycle.
;
; ABI CONTRACT:
;   - Canonical internal System V AMD64: args in rdi, rsi, rdx, rcx, r8, r9;
;     additional args on stack right-to-left; return status in rax.
;   - Callee-saved GPRs (rbx, rbp, r12..r15) preserved via FN_PROLOGUE /
;     FN_EPILOGUE. SSE2 functions touching xmm6..xmm15 also invoke
;     WIN64_SAVE_XMM6_15 / WIN64_RESTORE_XMM6_15.
;   - All secret stack buffers and decrypted plaintext on MAC failure are
;     explicitly zeroized via aegis_zeroize before returning.
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

extern aegis_aead_seal
extern aegis_aead_open

section .rodata
    align 8
_aead_mod_name:
    db "crypto_aead", 0
_aead_mod_ver:
    db "4.0.0-x86_64-sse2", 0

section .data
    align 8
_aead_component_info:
    dq 0                            ; populated RIP-relatively on first query
    dq 0
    dq 4100                         ; approximate module LOC hint
    dq (CRYPTO_AEAD_CAP_CHACHA20 | CRYPTO_AEAD_CAP_POLY1305 | \
        CRYPTO_AEAD_CAP_AES128_GCM | CRYPTO_AEAD_CAP_SSE2 | \
        CRYPTO_AEAD_CAP_CONSTTIME)

section .text
global crypto_aead_component_info
global crypto_aead_fill_vtable
global crypto_aead_cipher_info
global crypto_aead_validate_key_material
global crypto_aead_key_material_init
global crypto_aead_key_material_zeroize

; ============================================================================
; crypto_aead_component_info() -> rax = const aegis_component_info*
; ----------------------------------------------------------------------------
; Purpose   : Return pointer to static component metadata descriptor.
; Inputs    : None.
; Return    : rax = pointer to 32-byte aegis_component_info struct.
; Clobbered : rax.
; Stack     : Leaf function, no frame.
; ============================================================================
crypto_aead_component_info:
    lea rax, [rel _aead_component_info]
    lea rcx, [rel _aead_mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _aead_mod_ver]
    mov [rax + aegis_component_info.version_ptr], rcx
    ret

; ============================================================================
; crypto_aead_fill_vtable(rdi=out_vtable*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Populate an aegis_aead_vtable struct with module entrypoints.
; Inputs    : rdi = aegis_aead_vtable* out_vtable (16 bytes).
; Return    : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1) if rdi == NULL.
; Clobbered : rax, rcx.
; Stack     : Leaf function, no frame.
; ============================================================================
crypto_aead_fill_vtable:
    test rdi, rdi
    jz .inval
    lea rax, [rel aegis_aead_seal]
    mov [rdi + aegis_aead_vtable.seal], rax
    lea rcx, [rel aegis_aead_open]
    mov [rdi + aegis_aead_vtable.open], rcx
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; crypto_aead_cipher_info(edi=cipher_id, rsi=key_len_out*, rdx=nonce_len_out*,
;                         rcx=tag_len_out*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Query canonical key, nonce, and tag byte lengths for a cipher ID.
;             Any output pointer may be NULL if caller does not need that field.
; Inputs    : edi = aegis_cipher_id (1=CHACHA20_POLY1305, 2=AES_128_GCM)
;             rsi = qword* key_len_out (nullable)
;             rdx = qword* nonce_len_out (nullable)
;             rcx = qword* tag_len_out (nullable)
; Return    : rax = AEGIS_OK or AEGIS_ERR_UNSUPPORTED.
; Clobbered : rax, r8, r9, r10.
; Stack     : Leaf function, no frame.
; ============================================================================
crypto_aead_cipher_info:
    cmp edi, AEGIS_CIPHER_CHACHA20_POLY1305
    je .chacha
    cmp edi, AEGIS_CIPHER_AES_128_GCM
    je .aesgcm
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret

.chacha:
    mov r8, CHACHA20_KEY_LEN
    mov r9, CHACHA20_NONCE_LEN
    mov r10, POLY1305_TAG_LEN
    jmp .write_out

.aesgcm:
    mov r8, AES128_KEY_LEN
    mov r9, GCM_IV_DEFAULT_LEN
    mov r10, GCM_TAG_LEN

.write_out:
    test rsi, rsi
    jz .skip_key
    mov [rsi], r8
.skip_key:
    test rdx, rdx
    jz .skip_nonce
    mov [rdx], r9
.skip_nonce:
    test rcx, rcx
    jz .ok
    mov [rcx], r10
.ok:
    xor eax, eax
    ret

; ============================================================================
; crypto_aead_validate_key_material(rdi=key_mat*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Validate aegis_key_material cipher_id and sequence limits.
; Inputs    : rdi = const aegis_key_material* key_mat.
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, AEGIS_ERR_UNSUPPORTED, or
;                   AEGIS_ERR_SEQ_LIMIT.
; Clobbered : rax, rcx, rdx.
; Stack     : Leaf function, no frame.
; ============================================================================
crypto_aead_validate_key_material:
    test rdi, rdi
    jz .inval

    mov eax, [rdi + aegis_key_material.cipher_id]
    cmp eax, AEGIS_CIPHER_CHACHA20_POLY1305
    je .check_seq
    cmp eax, AEGIS_CIPHER_AES_128_GCM
    je .check_seq
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret

.check_seq:
    mov rcx, [rdi + aegis_key_material.seq_limit]
    test rcx, rcx
    jz .ok
    mov rdx, [rdi + aegis_key_material.seq]
    cmp rdx, rcx
    jae .seq_limit
.ok:
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.seq_limit:
    mov rax, AEGIS_ERR_SEQ_LIMIT
    ret

; ============================================================================
; crypto_aead_key_material_init(rdi=key_mat*, esi=cipher_id, rdx=key_ptr,
;                               rcx=key_len, r8=iv12, r9=seq_limit) -> status
; ----------------------------------------------------------------------------
; Purpose   : Safely populate an aegis_key_material struct, validating key
;             length against cipher_id and zeroizing unused tail bytes.
; Inputs    : rdi = aegis_key_material* out
;             esi = aegis_cipher_id
;             rdx = const uint8_t* key_ptr
;             rcx = size_t key_len (32 for ChaCha20-Poly1305, 16 for AES-128-GCM)
;             r8  = const uint8_t* iv12 (nullable; zeroed if NULL)
;             r9  = uint64_t seq_limit (0 = unlimited)
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_UNSUPPORTED.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
crypto_aead_key_material_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi                    ; out key_mat*
    mov r13d, esi                   ; cipher_id
    mov r14, rdx                    ; key_ptr
    mov r15, rcx                    ; key_len
    mov rbx, r8                     ; iv12 (or NULL)
    ; Keep seq_limit across calls in [rbp] or push/pop? Wait: r9 is volatile.
    push r9
    sub rsp, 8                      ; maintain 16-byte stack alignment

    ; Validate cipher_id & expected key length
    cmp r13d, AEGIS_CIPHER_CHACHA20_POLY1305
    je .expect_32
    cmp r13d, AEGIS_CIPHER_AES_128_GCM
    je .expect_16
    add rsp, 16
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 0

.expect_32:
    cmp r15, CHACHA20_KEY_LEN
    jne .bad_len
    jmp .zero_struct

.expect_16:
    cmp r15, AES128_KEY_LEN
    jne .bad_len

.zero_struct:
    mov rdi, r12
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize

    mov [r12 + aegis_key_material.cipher_id], r13d
    mov dword [r12 + aegis_key_material.epoch], 0
    mov dword [r12 + aegis_key_material.flags], AEAD_FLAG_INITIALIZED

    ; Copy key bytes
    lea rdi, [r12 + aegis_key_material.key]
    mov rsi, r14
    mov rdx, r15
    call aegis_memcpy

    ; Copy 12-byte static IV if supplied
    test rbx, rbx
    jz .set_seq
    lea rdi, [r12 + aegis_key_material.iv]
    mov rsi, rbx
    mov rdx, TLS_IV_LEN
    call aegis_memcpy

.set_seq:
    add rsp, 8
    pop r9
    mov qword [r12 + aegis_key_material.seq], 0
    mov [r12 + aegis_key_material.seq_limit], r9
    mov qword [r12 + aegis_key_material.bytes_used], 0
    xor eax, eax
    FN_EPILOGUE 0

.bad_len:
    add rsp, 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; crypto_aead_key_material_zeroize(rdi=key_mat*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Securely wipe all key and IV bytes inside aegis_key_material.
; Inputs    : rdi = aegis_key_material* key_mat.
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdi, rsi.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
crypto_aead_key_material_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_KEY_MATERIAL_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
