; ============================================================================
; src/crypto_hash/hmac.asm — RFC 2104 / RFC 4231 HMAC-SHA256 & HMAC-SHA1
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; Exports:
;   hmac_sha256_init     - Initialize HMAC-SHA256 context with key
;   hmac_sha256_update   - Feed message bytes into HMAC-SHA256 context
;   hmac_sha256_final    - Finalize HMAC-SHA256, emit 32B MAC, zeroize ctx
;   hmac_sha256          - One-shot HMAC-SHA256(key, klen, data, dlen, out32)
;   hmac_sha256_zeroize  - Securely wipe hmac_sha256_ctx
;   hmac_sha256_verify   - Constant-time HMAC-SHA256 tag verification
;   hmac_sha1_init       - Initialize HMAC-SHA1 context with key
;   hmac_sha1_update     - Feed message bytes into HMAC-SHA1 context
;   hmac_sha1_final      - Finalize HMAC-SHA1, emit 20B MAC, zeroize ctx
;   hmac_sha1            - One-shot HMAC-SHA1(key, klen, data, dlen, out20)
;   hmac_sha1_zeroize    - Securely wipe hmac_sha1_ctx
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_HMAC
%include "crypto_hash.inc"

section .rodata
align 16
_hmac_ipad_vec: times 16 db HMAC_IPAD_BYTE
_hmac_opad_vec: times 16 db HMAC_OPAD_BYTE

section .text
global hmac_sha256_init
global hmac_sha256_update
global hmac_sha256_final
global hmac_sha256
global hmac_sha256_zeroize
global hmac_sha256_verify
global hmac_sha1_init
global hmac_sha1_update
global hmac_sha1_final
global hmac_sha1
global hmac_sha1_zeroize

; ============================================================================
; hmac_sha256_init(rdi = hmac_sha256_ctx* ctx, rsi = key, rdx = key_len)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Derives 64-byte padded key K0 (hashing keys > 64 bytes via SHA-256),
;            absorbs (K0 ^ ipad) into ctx->inner and (K0 ^ opad) into ctx->outer,
;            and wipes temporary key buffers from stack.
; Inputs:    rdi = pointer to hmac_sha256_ctx (224 bytes)
;            rsi = pointer to key bytes (may be NULL if key_len == 0)
;            rdx = key length in bytes
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11, xmm0..xmm2 (flags)
; Stack:     CH_PROLOGUE 128
;            [rbp + 0  .. 63]  = k0[64]
;            [rbp + 64 .. 127] = pad[64]
; ============================================================================
hmac_sha256_init:
    CH_PROLOGUE 128
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .key_ok
    test rsi, rsi
    jz .inval

.key_ok:
    mov r12, rdi                    ; ctx
    mov r13, rsi                    ; key
    mov r14, rdx                    ; key_len

    ; Zero k0[0..63]
    pxor xmm0, xmm0
    movdqu [rbp + 0],  xmm0
    movdqu [rbp + 16], xmm0
    movdqu [rbp + 32], xmm0
    movdqu [rbp + 48], xmm0

    test r14, r14
    jz .pads_ready
    cmp r14, HMAC_BLOCK_SIZE
    ja .hash_long_key

    ; key_len <= 64: copy directly into k0
    lea rdi, [rbp + 0]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    jmp .pads_ready

.hash_long_key:
    ; key_len > 64: k0[0..31] = SHA256(key, key_len)
    mov rdi, r13
    mov rsi, r14
    lea rdx, [rbp + 0]
    call sha256_hash
    test rax, rax
    js .err_wipe

.pads_ready:
    ; Compute pad = k0 ^ 0x36 (ipad) using SSE2
    movdqu xmm1, [rel _hmac_ipad_vec]
    movdqu xmm0, [rbp + 0]
    pxor xmm0, xmm1
    movdqu [rbp + 64], xmm0
    movdqu xmm0, [rbp + 16]
    pxor xmm0, xmm1
    movdqu [rbp + 80], xmm0
    movdqu xmm0, [rbp + 32]
    pxor xmm0, xmm1
    movdqu [rbp + 96], xmm0
    movdqu xmm0, [rbp + 48]
    pxor xmm0, xmm1
    movdqu [rbp + 112], xmm0

    lea rdi, [r12 + hmac_sha256_ctx.inner]
    call sha256_init
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha256_ctx.inner]
    lea rsi, [rbp + 64]
    mov rdx, HMAC_BLOCK_SIZE
    call sha256_update
    test rax, rax
    js .err_wipe

    ; Compute pad = k0 ^ 0x5c (opad) using SSE2
    movdqu xmm1, [rel _hmac_opad_vec]
    movdqu xmm0, [rbp + 0]
    pxor xmm0, xmm1
    movdqu [rbp + 64], xmm0
    movdqu xmm0, [rbp + 16]
    pxor xmm0, xmm1
    movdqu [rbp + 80], xmm0
    movdqu xmm0, [rbp + 32]
    pxor xmm0, xmm1
    movdqu [rbp + 96], xmm0
    movdqu xmm0, [rbp + 48]
    pxor xmm0, xmm1
    movdqu [rbp + 112], xmm0

    lea rdi, [r12 + hmac_sha256_ctx.outer]
    call sha256_init
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha256_ctx.outer]
    lea rsi, [rbp + 64]
    mov rdx, HMAC_BLOCK_SIZE
    call sha256_update
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, 128
    call crypto_zeroize

    xor eax, eax
    CH_EPILOGUE 128

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 128

.err_wipe:
    mov r15, rax
    lea rdi, [rbp + 0]
    mov rsi, 128
    call crypto_zeroize
    mov rdi, r12
    call hmac_sha256_zeroize
    mov rax, r15
    CH_EPILOGUE 128

; ============================================================================
; hmac_sha256_update(rdi = hmac_sha256_ctx* ctx, rsi = data, rdx = len)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Streams message data into the inner SHA-256 context.
; Inputs:    rdi = pointer to hmac_sha256_ctx
;            rsi = pointer to data
;            rdx = length in bytes
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
hmac_sha256_update:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval

    lea rdi, [rdi + hmac_sha256_ctx.inner]
    call sha256_update
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; hmac_sha256_final(rdi = hmac_sha256_ctx* ctx, rsi = out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Completes inner hash, computes outer SHA-256 over inner digest,
;            writes 32-byte MAC to out32, and wipes ctx + stack digest.
; Inputs:    rdi = pointer to hmac_sha256_ctx
;            rsi = pointer to 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 32 (inner_digest[32])
; ============================================================================
hmac_sha256_final:
    CH_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; ctx
    mov r13, rsi                    ; out32

    lea rdi, [r12 + hmac_sha256_ctx.inner]
    lea rsi, [rbp + 0]
    call sha256_final
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha256_ctx.outer]
    lea rsi, [rbp + 0]
    mov rdx, SHA256_DIGEST_SIZE
    call sha256_update
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha256_ctx.outer]
    mov rsi, r13
    call sha256_final
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize

    mov rdi, r12
    call hmac_sha256_zeroize

    xor eax, eax
    CH_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 32

.err_wipe:
    mov r14, rax
    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize
    mov rdi, r12
    call hmac_sha256_zeroize
    mov rax, r14
    CH_EPILOGUE 32

; ============================================================================
; hmac_sha256(rdi = key, rsi = key_len, rdx = data, rcx = data_len, r8 = out32)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   One-shot HMAC-SHA256 computation.
; Inputs:    rdi = key pointer (may be NULL if key_len == 0)
;            rsi = key_len
;            rdx = data pointer (may be NULL if data_len == 0)
;            rcx = data_len
;            r8  = output 32-byte MAC buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 224 (hmac_sha256_ctx)
; ============================================================================
hmac_sha256:
    CH_PROLOGUE HMAC_SHA256_CTX_SIZE
    test r8, r8
    jz .inval

    mov r12, rdx                    ; data
    mov r13, rcx                    ; data_len
    mov r14, r8                     ; out32

    mov rdx, rsi                    ; key_len
    mov rsi, rdi                    ; key
    lea rdi, [rbp + 0]              ; ctx
    call hmac_sha256_init
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, r12
    mov rdx, r13
    call hmac_sha256_update
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, r14
    call hmac_sha256_final
    CH_EPILOGUE HMAC_SHA256_CTX_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE HMAC_SHA256_CTX_SIZE

.err_wipe:
    mov r15, rax
    lea rdi, [rbp + 0]
    call hmac_sha256_zeroize
    mov rax, r15
    CH_EPILOGUE HMAC_SHA256_CTX_SIZE

; ============================================================================
; hmac_sha256_zeroize(rdi = hmac_sha256_ctx* ctx) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes an hmac_sha256_ctx structure.
; Inputs:    rdi = pointer to hmac_sha256_ctx
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
hmac_sha256_zeroize:
    CH_PROLOGUE 0
    mov rsi, HMAC_SHA256_CTX_SIZE
    call crypto_zeroize
    CH_EPILOGUE 0

; ============================================================================
; hmac_sha256_verify(rdi = key, rsi = key_len, rdx = data, rcx = data_len,
;                    r8 = expected32) -> rax = 1 / 0 / err
; ----------------------------------------------------------------------------
; Purpose:   Computes HMAC-SHA256 and verifies tag in constant time.
; Inputs:    rdi = key pointer
;            rsi = key_len
;            rdx = data pointer
;            rcx = data_len
;            r8  = expected 32-byte tag
; Return:    rax = 1 if tag matches, 0 if mismatch, < 0 on error
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 32 (computed32)
; ============================================================================
hmac_sha256_verify:
    CH_PROLOGUE 32
    test r8, r8
    jz .inval

    mov r12, r8                     ; expected32
    lea r8, [rbp + 0]               ; computed32
    call hmac_sha256
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, r12
    mov rdx, SHA256_DIGEST_SIZE
    call crypto_digest_eq
    mov r13, rax

    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize

    mov rax, r13
    CH_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 32

.err_wipe:
    mov r13, rax
    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize
    mov rax, r13
    CH_EPILOGUE 32

; ============================================================================
; hmac_sha1_init(rdi = hmac_sha1_ctx* ctx, rsi = key, rdx = key_len)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Initializes HMAC-SHA1 context (hashes keys > 64B via SHA-1).
; Inputs:    rdi = pointer to hmac_sha1_ctx (224 bytes)
;            rsi = pointer to key bytes
;            rdx = key length in bytes
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11, xmm0..xmm1 (flags)
; Stack:     CH_PROLOGUE 128
; ============================================================================
hmac_sha1_init:
    CH_PROLOGUE 128
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .key_ok
    test rsi, rsi
    jz .inval

.key_ok:
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    pxor xmm0, xmm0
    movdqu [rbp + 0],  xmm0
    movdqu [rbp + 16], xmm0
    movdqu [rbp + 32], xmm0
    movdqu [rbp + 48], xmm0

    test r14, r14
    jz .pads_ready
    cmp r14, HMAC_BLOCK_SIZE
    ja .hash_long_key

    lea rdi, [rbp + 0]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    jmp .pads_ready

.hash_long_key:
    mov rdi, r13
    mov rsi, r14
    lea rdx, [rbp + 0]
    call sha1_hash
    test rax, rax
    js .err_wipe

.pads_ready:
    movdqu xmm1, [rel _hmac_ipad_vec]
    movdqu xmm0, [rbp + 0]
    pxor xmm0, xmm1
    movdqu [rbp + 64], xmm0
    movdqu xmm0, [rbp + 16]
    pxor xmm0, xmm1
    movdqu [rbp + 80], xmm0
    movdqu xmm0, [rbp + 32]
    pxor xmm0, xmm1
    movdqu [rbp + 96], xmm0
    movdqu xmm0, [rbp + 48]
    pxor xmm0, xmm1
    movdqu [rbp + 112], xmm0

    lea rdi, [r12 + hmac_sha1_ctx.inner]
    call sha1_init
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha1_ctx.inner]
    lea rsi, [rbp + 64]
    mov rdx, HMAC_BLOCK_SIZE
    call sha1_update
    test rax, rax
    js .err_wipe

    movdqu xmm1, [rel _hmac_opad_vec]
    movdqu xmm0, [rbp + 0]
    pxor xmm0, xmm1
    movdqu [rbp + 64], xmm0
    movdqu xmm0, [rbp + 16]
    pxor xmm0, xmm1
    movdqu [rbp + 80], xmm0
    movdqu xmm0, [rbp + 32]
    pxor xmm0, xmm1
    movdqu [rbp + 96], xmm0
    movdqu xmm0, [rbp + 48]
    pxor xmm0, xmm1
    movdqu [rbp + 112], xmm0

    lea rdi, [r12 + hmac_sha1_ctx.outer]
    call sha1_init
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha1_ctx.outer]
    lea rsi, [rbp + 64]
    mov rdx, HMAC_BLOCK_SIZE
    call sha1_update
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, 128
    call crypto_zeroize

    xor eax, eax
    CH_EPILOGUE 128

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 128

.err_wipe:
    mov r15, rax
    lea rdi, [rbp + 0]
    mov rsi, 128
    call crypto_zeroize
    mov rdi, r12
    call hmac_sha1_zeroize
    mov rax, r15
    CH_EPILOGUE 128

; ============================================================================
; hmac_sha1_update(rdi = hmac_sha1_ctx* ctx, rsi = data, rdx = len)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Streams message data into the inner SHA-1 context.
; Inputs:    rdi = pointer to hmac_sha1_ctx
;            rsi = pointer to data
;            rdx = length in bytes
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
hmac_sha1_update:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval

    lea rdi, [rdi + hmac_sha1_ctx.inner]
    call sha1_update
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; hmac_sha1_final(rdi = hmac_sha1_ctx* ctx, rsi = out20) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Finalizes HMAC-SHA1, emits 20-byte MAC, and wipes ctx.
; Inputs:    rdi = pointer to hmac_sha1_ctx
;            rsi = pointer to 20-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 32 (inner_digest[20] + pad)
; ============================================================================
hmac_sha1_final:
    CH_PROLOGUE 32
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi

    lea rdi, [r12 + hmac_sha1_ctx.inner]
    lea rsi, [rbp + 0]
    call sha1_final
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha1_ctx.outer]
    lea rsi, [rbp + 0]
    mov rdx, SHA1_DIGEST_SIZE
    call sha1_update
    test rax, rax
    js .err_wipe

    lea rdi, [r12 + hmac_sha1_ctx.outer]
    mov rsi, r13
    call sha1_final
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize

    mov rdi, r12
    call hmac_sha1_zeroize

    xor eax, eax
    CH_EPILOGUE 32

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 32

.err_wipe:
    mov r14, rax
    lea rdi, [rbp + 0]
    mov rsi, 32
    call crypto_zeroize
    mov rdi, r12
    call hmac_sha1_zeroize
    mov rax, r14
    CH_EPILOGUE 32

; ============================================================================
; hmac_sha1(rdi = key, rsi = key_len, rdx = data, rcx = data_len, r8 = out20)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   One-shot HMAC-SHA1 computation.
; Inputs:    rdi = key pointer
;            rsi = key_len
;            rdx = data pointer
;            rcx = data_len
;            r8  = output 20-byte MAC buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 224 (hmac_sha1_ctx)
; ============================================================================
hmac_sha1:
    CH_PROLOGUE HMAC_SHA1_CTX_SIZE
    test r8, r8
    jz .inval

    mov r12, rdx
    mov r13, rcx
    mov r14, r8

    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rbp + 0]
    call hmac_sha1_init
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, r12
    mov rdx, r13
    call hmac_sha1_update
    test rax, rax
    js .err_wipe

    lea rdi, [rbp + 0]
    mov rsi, r14
    call hmac_sha1_final
    CH_EPILOGUE HMAC_SHA1_CTX_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE HMAC_SHA1_CTX_SIZE

.err_wipe:
    mov r15, rax
    lea rdi, [rbp + 0]
    call hmac_sha1_zeroize
    mov rax, r15
    CH_EPILOGUE HMAC_SHA1_CTX_SIZE

; ============================================================================
; hmac_sha1_zeroize(rdi = hmac_sha1_ctx* ctx) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes an hmac_sha1_ctx structure.
; Inputs:    rdi = pointer to hmac_sha1_ctx
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
hmac_sha1_zeroize:
    CH_PROLOGUE 0
    mov rsi, HMAC_SHA1_CTX_SIZE
    call crypto_zeroize
    CH_EPILOGUE 0
