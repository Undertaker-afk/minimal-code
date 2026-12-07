; ============================================================================
; src/crypto_hash/sha1.asm — FIPS 180-4 / RFC 3174 SHA-1 implementation
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; Exports:
;   sha1_init             - Initialize streaming sha1_ctx
;   sha1_compress_block   - Compress single 64-byte block into state[5]
;   sha1_compress_blocks  - Compress N contiguous 64-byte blocks
;   sha1_update           - Stream arbitrary byte slice into context
;   sha1_final            - Apply padding, emit 20-byte BE digest
;   sha1_hash             - One-shot SHA-1(data, len, out20)
;   sha1_clone            - Snapshot sha1_ctx
;   sha1_zeroize          - Securely wipe sha1_ctx
;   sha1_hash_slice       - One-shot SHA-1 over aegis_slice*
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_SHA1
%include "crypto_hash.inc"

section .rodata
align 16
; FIPS 180-4 §5.3.1 Initial Hash Values H^(0)[0..4]
_sha1_iv:
    dd 0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0

; SHA-1 Round Constants
%define SHA1_K_00_19    0x5a827999
%define SHA1_K_20_39    0x6ed9eba1
%define SHA1_K_40_59    0x8f1bbcdc
%define SHA1_K_60_79    0xca62c1d6

section .text
global sha1_init
global sha1_compress_block
global sha1_compress_blocks
global sha1_update
global sha1_final
global sha1_hash
global sha1_clone
global sha1_zeroize
global sha1_hash_slice

; ============================================================================
; sha1_init(rdi = sha1_ctx* ctx) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Initializes SHA-1 context with FIPS 180-4 IV and zero counters.
; Inputs:    rdi = pointer to sha1_ctx (112 bytes)
; Return:    rax = AEGIS_OK (0), or AEGIS_ERR_INVAL (-1) if ctx == NULL
; Clobbers:  rax, rcx, xmm0 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_init:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval

    lea rax, [rel _sha1_iv]
    movdqu xmm0, [rax + 0]
    movdqu [rdi + sha1_ctx.state + 0], xmm0
    mov ecx, [rax + 16]
    mov [rdi + sha1_ctx.state + 16], ecx

    xor eax, eax
    mov [rdi + sha1_ctx.reserved0], eax
    mov [rdi + sha1_ctx.total_bytes], rax
    mov [rdi + sha1_ctx.buf_len], rax
    mov [rdi + sha1_ctx.reserved1], rax

    pxor xmm0, xmm0
    movdqu [rdi + sha1_ctx.buf + 0], xmm0
    movdqu [rdi + sha1_ctx.buf + 16], xmm0
    movdqu [rdi + sha1_ctx.buf + 32], xmm0
    movdqu [rdi + sha1_ctx.buf + 48], xmm0

    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; sha1_compress_block(rdi = uint32_t state[5], rsi = const uint8_t blk[64])
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Compresses a single 64-byte big-endian block into 5-word state.
;            Wipes the temporary 80-dword message schedule before returning.
; Inputs:    rdi = pointer to 5-dword state array (sha1_ctx.state)
;            rsi = pointer to 64-byte input block
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 336
;            [rbp + 0 .. 319]  = W[0..79] (320 bytes)
;            [rbp + 320]       = saved state pointer (8 bytes)
;            [rbp + 328]       = padding (8 bytes)
; ============================================================================
sha1_compress_block:
    CH_PROLOGUE 336
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov [rbp + 320], rdi            ; save state pointer

    ; 1. Load W[0..15] (big-endian)
    xor rcx, rcx
.load_w:
    mov eax, [rsi + rcx * 4]
    bswap eax
    mov [rbp + rcx * 4], eax
    inc rcx
    cmp rcx, 16
    jb .load_w

    ; 2. Expand W[16..79]:
    ;    W[t] = rol(W[t-3] ^ W[t-8] ^ W[t-14] ^ W[t-16], 1)
.expand_w:
    mov eax, [rbp + rcx * 4 - 3 * 4]
    xor eax, [rbp + rcx * 4 - 8 * 4]
    xor eax, [rbp + rcx * 4 - 14 * 4]
    xor eax, [rbp + rcx * 4 - 16 * 4]
    rol eax, 1
    mov [rbp + rcx * 4], eax
    inc rcx
    cmp rcx, 80
    jb .expand_w

    ; 3. Load working variables a..e into r8d..r12d
    mov rdi, [rbp + 320]
    mov r8d,  [rdi + 0]             ; a
    mov r9d,  [rdi + 4]             ; b
    mov r10d, [rdi + 8]             ; c
    mov r11d, [rdi + 12]            ; d
    mov r12d, [rdi + 16]            ; e

    ; 4a. Rounds 0..19: f = d ^ (b & (c ^ d)), K = 0x5a827999
    xor rcx, rcx
.r00_19:
    mov eax, r10d
    xor eax, r11d
    and eax, r9d
    xor eax, r11d                   ; eax = Ch(b, c, d)

    mov edx, r8d
    rol edx, 5
    add eax, edx
    add eax, r12d
    add eax, SHA1_K_00_19
    add eax, [rbp + rcx * 4]        ; eax = temp

    mov r12d, r11d                  ; e = d
    mov r11d, r10d                  ; d = c
    mov r10d, r9d
    rol r10d, 30                    ; c = rol(b, 30)
    mov r9d, r8d                    ; b = a
    mov r8d, eax                    ; a = temp

    inc rcx
    cmp rcx, 20
    jb .r00_19

    ; 4b. Rounds 20..39: f = b ^ c ^ d, K = 0x6ed9eba1
.r20_39:
    mov eax, r9d
    xor eax, r10d
    xor eax, r11d                   ; eax = Parity(b, c, d)

    mov edx, r8d
    rol edx, 5
    add eax, edx
    add eax, r12d
    add eax, SHA1_K_20_39
    add eax, [rbp + rcx * 4]

    mov r12d, r11d
    mov r11d, r10d
    mov r10d, r9d
    rol r10d, 30
    mov r9d, r8d
    mov r8d, eax

    inc rcx
    cmp rcx, 40
    jb .r20_39

    ; 4c. Rounds 40..59: f = (b & c) | (d & (b | c)), K = 0x8f1bbcdc
.r40_59:
    mov eax, r9d
    or eax, r10d
    and eax, r11d
    mov edx, r9d
    and edx, r10d
    or eax, edx                     ; eax = Maj(b, c, d)

    mov edx, r8d
    rol edx, 5
    add eax, edx
    add eax, r12d
    add eax, SHA1_K_40_59
    add eax, [rbp + rcx * 4]

    mov r12d, r11d
    mov r11d, r10d
    mov r10d, r9d
    rol r10d, 30
    mov r9d, r8d
    mov r8d, eax

    inc rcx
    cmp rcx, 60
    jb .r40_59

    ; 4d. Rounds 60..79: f = b ^ c ^ d, K = 0xca62c1d6
.r60_79:
    mov eax, r9d
    xor eax, r10d
    xor eax, r11d

    mov edx, r8d
    rol edx, 5
    add eax, edx
    add eax, r12d
    add eax, SHA1_K_60_79
    add eax, [rbp + rcx * 4]

    mov r12d, r11d
    mov r11d, r10d
    mov r10d, r9d
    rol r10d, 30
    mov r9d, r8d
    mov r8d, eax

    inc rcx
    cmp rcx, 80
    jb .r60_79

    ; 5. Accumulate working variables back into state[0..4]
    mov rdi, [rbp + 320]
    add [rdi + 0],  r8d
    add [rdi + 4],  r9d
    add [rdi + 8],  r10d
    add [rdi + 12], r11d
    add [rdi + 16], r12d

    ; 6. Wipe W[0..79] on stack
    pxor xmm0, xmm0
    xor rcx, rcx
.wipe_w:
    movdqu [rbp + rcx], xmm0
    add rcx, 16
    cmp rcx, 320
    jb .wipe_w
    lfence

    xor eax, eax
    CH_EPILOGUE 336

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 336

; ============================================================================
; sha1_compress_blocks(rdi = state[5], rsi = blocks, rdx = num_blocks)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Compresses num_blocks consecutive 64-byte blocks.
; Inputs:    rdi = pointer to state[5]
;            rsi = pointer to block data
;            rdx = number of 64-byte blocks
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_compress_blocks:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .done
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

.blk_loop:
    mov rdi, r12
    mov rsi, r13
    call sha1_compress_block
    test rax, rax
    js .err_out
    add r13, SHA1_BLOCK_SIZE
    dec r14
    jnz .blk_loop

.done:
    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    CH_EPILOGUE 0

; ============================================================================
; sha1_update(rdi = sha1_ctx* ctx, rsi = data, rdx = len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Feeds arbitrary-length input into streaming SHA-1 context.
; Inputs:    rdi = pointer to sha1_ctx
;            rsi = pointer to input bytes (may be NULL if len == 0)
;            rdx = byte count
; Return:    rax = AEGIS_OK (0), AEGIS_ERR_INVAL (-1), or AEGIS_ERR_OVERFLOW (-5)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_update:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    mov rax, [rdi + sha1_ctx.total_bytes]
    mov r8, rax
    add r8, rdx
    jc .overflow
    mov r9, SHA1_MAX_BYTES
    cmp r8, r9
    ja .overflow
    mov [rdi + sha1_ctx.total_bytes], r8

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    mov r15, [r12 + sha1_ctx.buf_len]
    test r15, r15
    jz .full_blocks

    mov rbx, SHA1_BLOCK_SIZE
    sub rbx, r15
    cmp r14, rbx
    jb .partial_only

    lea rdi, [r12 + sha1_ctx.buf + r15]
    mov rsi, r13
    mov rdx, rbx
    call aegis_memcpy

    add r13, rbx
    sub r14, rbx
    mov qword [r12 + sha1_ctx.buf_len], 0

    mov rdi, r12
    lea rsi, [r12 + sha1_ctx.buf]
    call sha1_compress_block
    test rax, rax
    js .err_out

.full_blocks:
    cmp r14, SHA1_BLOCK_SIZE
    jb .trailing

    mov rbx, r14
    shr rbx, 6
    mov rdi, r12
    mov rsi, r13
    mov rdx, rbx
    call sha1_compress_blocks
    test rax, rax
    js .err_out

    shl rbx, 6
    add r13, rbx
    sub r14, rbx

.trailing:
    test r14, r14
    jz .ok

    lea rdi, [r12 + sha1_ctx.buf]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    mov [r12 + sha1_ctx.buf_len], r14
    jmp .ok

.partial_only:
    lea rdi, [r12 + sha1_ctx.buf + r15]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    add r15, r14
    mov [r12 + sha1_ctx.buf_len], r15

.ok:
    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
.err_out:
    CH_EPILOGUE 0

; ============================================================================
; sha1_final(rdi = sha1_ctx* ctx, rsi = uint8_t out20[20]) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Finalizes SHA-1 with FIPS 180-4 padding, emits 20-byte BE digest,
;            and zeroizes ctx.
; Inputs:    rdi = pointer to sha1_ctx
;            rsi = pointer to 20-byte output buffer
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_final:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi
    mov r13, rsi

    mov r14, [r12 + sha1_ctx.buf_len]
    cmp r14, SHA1_BLOCK_SIZE
    jae .inval

    mov byte [r12 + sha1_ctx.buf + r14], 0x80
    inc r14

    cmp r14, SHA1_PAD_BOUNDARY
    jbe .pad_last_block

    lea rdi, [r12 + sha1_ctx.buf + r14]
    xor esi, esi
    mov rdx, SHA1_BLOCK_SIZE
    sub rdx, r14
    call aegis_memset

    mov rdi, r12
    lea rsi, [r12 + sha1_ctx.buf]
    call sha1_compress_block
    test rax, rax
    js .err_out
    xor r14, r14

.pad_last_block:
    mov rdx, SHA1_PAD_BOUNDARY
    sub rdx, r14
    jz .write_bitlen
    lea rdi, [r12 + sha1_ctx.buf + r14]
    xor esi, esi
    call aegis_memset

.write_bitlen:
    mov rax, [r12 + sha1_ctx.total_bytes]
    shl rax, 3
    bswap rax
    mov [r12 + sha1_ctx.buf + SHA1_PAD_BOUNDARY], rax

    mov rdi, r12
    lea rsi, [r12 + sha1_ctx.buf]
    call sha1_compress_block
    test rax, rax
    js .err_out

    xor rcx, rcx
.emit_loop:
    mov eax, [r12 + sha1_ctx.state + rcx * 4]
    bswap eax
    mov [r13 + rcx * 4], eax
    inc rcx
    cmp rcx, SHA1_STATE_WORDS
    jb .emit_loop

    mov rdi, r12
    mov rsi, SHA1_CTX_SIZE
    call crypto_zeroize

    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    CH_EPILOGUE 0

; ============================================================================
; sha1_hash(rdi = data, rsi = len, rdx = out20) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   One-shot SHA-1 digest computation.
; Inputs:    rdi = input data pointer (may be NULL if len == 0)
;            rsi = input length in bytes
;            rdx = output 20-byte digest buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 112 (sha1_ctx)
; ============================================================================
sha1_hash:
    CH_PROLOGUE SHA1_CTX_SIZE
    test rdx, rdx
    jz .inval
    test rsi, rsi
    jz .args_ok
    test rdi, rdi
    jz .inval

.args_ok:
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    lea rdi, [rbp + 0]
    call sha1_init
    test rax, rax
    js .err_out

    lea rdi, [rbp + 0]
    mov rsi, r12
    mov rdx, r13
    call sha1_update
    test rax, rax
    js .err_out

    lea rdi, [rbp + 0]
    mov rsi, r14
    call sha1_final
    CH_EPILOGUE SHA1_CTX_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE SHA1_CTX_SIZE

.err_out:
    mov r15, rax
    lea rdi, [rbp + 0]
    call sha1_zeroize
    mov rax, r15
    CH_EPILOGUE SHA1_CTX_SIZE

; ============================================================================
; sha1_clone(rdi = sha1_ctx* dst, rsi = const sha1_ctx* src) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Copies full SHA-1 context state.
; Inputs:    rdi = destination sha1_ctx
;            rsi = source sha1_ctx
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, xmm0..xmm6 (flags)
; Stack:     CH_PROLOGUE_SSE 0
; ============================================================================
sha1_clone:
    CH_PROLOGUE_SSE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    movdqu xmm0, [rsi + 0]
    movdqu xmm1, [rsi + 16]
    movdqu xmm2, [rsi + 32]
    movdqu xmm3, [rsi + 48]
    movdqu xmm4, [rsi + 64]
    movdqu xmm5, [rsi + 80]
    movdqu xmm6, [rsi + 96]

    movdqu [rdi + 0],  xmm0
    movdqu [rdi + 16], xmm1
    movdqu [rdi + 32], xmm2
    movdqu [rdi + 48], xmm3
    movdqu [rdi + 64], xmm4
    movdqu [rdi + 80], xmm5
    movdqu [rdi + 96], xmm6

    xor eax, eax
    CH_EPILOGUE_SSE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE_SSE 0

; ============================================================================
; sha1_zeroize(rdi = sha1_ctx* ctx) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes a sha1_ctx structure.
; Inputs:    rdi = pointer to sha1_ctx
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_zeroize:
    CH_PROLOGUE 0
    mov rsi, SHA1_CTX_SIZE
    call crypto_zeroize
    CH_EPILOGUE 0

; ============================================================================
; sha1_hash_slice(rdi = const aegis_slice* slice, rsi = out20) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes SHA-1 over an aegis_slice.
; Inputs:    rdi = pointer to aegis_slice
;            rsi = pointer to 20-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha1_hash_slice:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rdx, rsi
    mov rsi, [rdi + aegis_slice.len]
    mov rdi, [rdi + aegis_slice.ptr]
    call sha1_hash
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0
