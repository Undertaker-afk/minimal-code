; ============================================================================
; src/crypto_hash/sha256.asm — FIPS 180-4 SHA-256 implementation
; ============================================================================
; Module: crypto_hash (Worker w1)
; ISA:    x86-64 + SSE2 baseline only (Win64 & Linux ELF64 dual-ABI)
;
; Exports:
;   sha256_init             - Initialize streaming sha256_ctx
;   sha256_compress_block   - Compress single 64-byte block into state[8]
;   sha256_compress_blocks  - Compress N contiguous 64-byte blocks
;   sha256_update           - Stream arbitrary byte slice into context
;   sha256_final            - Apply FIPS 180-4 padding, emit 32B BE digest
;   sha256_hash             - One-shot SHA-256(data, len, out32)
;   sha256_clone            - Snapshot context for TLS 1.3 transcript forks
;   sha256_zeroize          - Securely wipe sha256_ctx
;   sha256_hash_buf         - One-shot SHA-256 over aegis_buf*
;   sha256_hash_slice       - One-shot SHA-256 over aegis_slice*
;   sha256_update_slice     - Stream aegis_slice* into context
; ============================================================================
default rel

%define CRYPTO_HASH_IMPL_SHA256
%include "crypto_hash.inc"

section .rodata
align 16
; FIPS 180-4 §5.3.3 Initial Hash Values H^(0)[0..7]
_sha256_iv:
    dd 0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a
    dd 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19

align 16
; FIPS 180-4 §4.2.2 SHA-256 Round Constants K[0..63]
_sha256_k:
    dd 0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5
    dd 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5
    dd 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3
    dd 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174
    dd 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc
    dd 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da
    dd 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7
    dd 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967
    dd 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13
    dd 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85
    dd 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3
    dd 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070
    dd 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5
    dd 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3
    dd 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208
    dd 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2

section .text
global sha256_init
global sha256_compress_block
global sha256_compress_blocks
global sha256_update
global sha256_final
global sha256_hash
global sha256_clone
global sha256_zeroize
global sha256_hash_buf
global sha256_hash_slice
global sha256_update_slice

; ============================================================================
; sha256_init(rdi = sha256_ctx* ctx) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Initializes SHA-256 context with FIPS 180-4 IV and zero counters.
; Inputs:    rdi = pointer to sha256_ctx (112 bytes)
; Return:    rax = AEGIS_OK (0), or AEGIS_ERR_INVAL (-1) if ctx == NULL
; Clobbers:  rax, rcx, xmm0, xmm1 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_init:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval

    lea rax, [rel _sha256_iv]
    movdqu xmm0, [rax + 0]
    movdqu xmm1, [rax + 16]
    movdqu [rdi + sha256_ctx.state + 0], xmm0
    movdqu [rdi + sha256_ctx.state + 16], xmm1

    xor eax, eax
    mov [rdi + sha256_ctx.total_bytes], rax
    mov [rdi + sha256_ctx.buf_len], rax

    pxor xmm0, xmm0
    movdqu [rdi + sha256_ctx.buf + 0], xmm0
    movdqu [rdi + sha256_ctx.buf + 16], xmm0
    movdqu [rdi + sha256_ctx.buf + 32], xmm0
    movdqu [rdi + sha256_ctx.buf + 48], xmm0

    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; sha256_compress_block(rdi = uint32_t state[8], rsi = const uint8_t blk[64])
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Compresses a single 64-byte big-endian message block into state.
;            Wipes the temporary 64-dword message schedule before returning.
; Inputs:    rdi = pointer to 8-dword state array (sha256_ctx.state)
;            rsi = pointer to 64-byte input block
; Return:    rax = AEGIS_OK (0), or AEGIS_ERR_INVAL (-1) if NULL
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 272
;            [rbp + 0 .. 255]  = W[0..63] (256 bytes)
;            [rbp + 256]       = saved state pointer (8 bytes)
;            [rbp + 264]       = padding (8 bytes)
; ============================================================================
sha256_compress_block:
    CH_PROLOGUE 272
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov [rbp + 256], rdi            ; save state pointer

    ; 1. Load W[0..15] from big-endian input block
    xor rcx, rcx
.load_w:
    mov eax, [rsi + rcx * 4]
    bswap eax
    mov [rbp + rcx * 4], eax
    inc rcx
    cmp rcx, 16
    jb .load_w

    ; 2. Expand W[16..63]
    ;    s0 = ror(W[t-15], 7) ^ ror(W[t-15], 18) ^ (W[t-15] >> 3)
    ;    s1 = ror(W[t-2], 17) ^ ror(W[t-2], 19)  ^ (W[t-2] >> 10)
    ;    W[t] = W[t-16] + s0 + W[t-7] + s1
.expand_w:
    mov eax, [rbp + rcx * 4 - 15 * 4]
    mov edx, eax
    mov r8d, eax
    ror eax, 7
    ror edx, 18
    shr r8d, 3
    xor eax, edx
    xor eax, r8d                    ; eax = s0

    mov edx, [rbp + rcx * 4 - 2 * 4]
    mov r8d, edx
    mov r9d, edx
    ror edx, 17
    ror r8d, 19
    shr r9d, 10
    xor edx, r8d
    xor edx, r9d                    ; edx = s1

    add eax, [rbp + rcx * 4 - 16 * 4]
    add eax, [rbp + rcx * 4 - 7 * 4]
    add eax, edx
    mov [rbp + rcx * 4], eax

    inc rcx
    cmp rcx, 64
    jb .expand_w

    ; 3. Load working variables a..h into r8d..r15d
    mov rdi, [rbp + 256]
    mov r8d,  [rdi + 0]             ; a
    mov r9d,  [rdi + 4]             ; b
    mov r10d, [rdi + 8]             ; c
    mov r11d, [rdi + 12]            ; d
    mov r12d, [rdi + 16]            ; e
    mov r13d, [rdi + 20]            ; f
    mov r14d, [rdi + 24]            ; g
    mov r15d, [rdi + 28]            ; h

    ; 4. Execute 64 compression rounds
    lea rsi, [rel _sha256_k]
    xor rcx, rcx

.round_loop:
    ; S1 = ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)
    mov eax, r12d
    mov edx, r12d
    mov ebx, r12d
    ror eax, 6
    ror edx, 11
    ror ebx, 25
    xor eax, edx
    xor eax, ebx                    ; eax = S1

    ; Ch(e, f, g) = g ^ (e & (f ^ g))
    mov edx, r13d
    xor edx, r14d
    and edx, r12d
    xor edx, r14d                   ; edx = Ch(e, f, g)

    ; temp1 = h + S1 + Ch + K[t] + W[t]
    add eax, r15d                   ; + h
    add eax, edx                    ; + Ch
    add eax, [rsi + rcx * 4]        ; + K[t]
    add eax, [rbp + rcx * 4]        ; + W[t] (eax = temp1)

    ; S0 = ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)
    mov edx, r8d
    mov ebx, r8d
    mov edi, r8d
    ror edx, 2
    ror ebx, 13
    ror edi, 22
    xor edx, ebx
    xor edx, edi                    ; edx = S0

    ; Maj(a, b, c) = (a & b) | (c & (a | b))
    mov ebx, r8d
    or ebx, r9d
    and ebx, r10d
    mov edi, r8d
    and edi, r9d
    or ebx, edi                     ; ebx = Maj(a, b, c)

    add edx, ebx                    ; edx = temp2 = S0 + Maj

    ; Shift working variables
    mov r15d, r14d                  ; h = g
    mov r14d, r13d                  ; g = f
    mov r13d, r12d                  ; f = e
    mov r12d, r11d
    add r12d, eax                   ; e = d + temp1
    mov r11d, r10d                  ; d = c
    mov r10d, r9d                   ; c = b
    mov r9d,  r8d                   ; b = a
    lea r8d,  [rax + rdx]           ; a = temp1 + temp2

    inc rcx
    cmp rcx, 64
    jb .round_loop

    ; 5. Accumulate working variables back into state[0..7]
    mov rdi, [rbp + 256]
    add [rdi + 0],  r8d
    add [rdi + 4],  r9d
    add [rdi + 8],  r10d
    add [rdi + 12], r11d
    add [rdi + 16], r12d
    add [rdi + 20], r13d
    add [rdi + 24], r14d
    add [rdi + 28], r15d

    ; 6. Wipe W[0..63] on stack
    pxor xmm0, xmm0
    xor rcx, rcx
.wipe_w:
    movdqu [rbp + rcx], xmm0
    add rcx, 16
    cmp rcx, 256
    jb .wipe_w
    lfence

    xor eax, eax
    CH_EPILOGUE 272

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 272

; ============================================================================
; sha256_compress_blocks(rdi = state[8], rsi = blocks, rdx = num_blocks)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Compresses num_blocks consecutive 64-byte blocks.
; Inputs:    rdi = pointer to state[8]
;            rsi = pointer to block data
;            rdx = number of 64-byte blocks
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_compress_blocks:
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
    call sha256_compress_block
    test rax, rax
    js .err_out
    add r13, SHA256_BLOCK_SIZE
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
; sha256_update(rdi = sha256_ctx* ctx, rsi = data, rdx = len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Feeds arbitrary-length input into streaming SHA-256 context.
;            Enforces FIPS 180-4 maximum message length (< 2^61 bytes).
; Inputs:    rdi = pointer to sha256_ctx
;            rsi = pointer to input bytes (may be NULL if len == 0)
;            rdx = byte count
; Return:    rax = AEGIS_OK (0), AEGIS_ERR_INVAL (-1), or AEGIS_ERR_OVERFLOW (-5)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_update:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .ok
    test rsi, rsi
    jz .inval

    ; Check total_bytes + len <= SHA256_MAX_BYTES (no 64-bit wrap)
    mov rax, [rdi + sha256_ctx.total_bytes]
    mov r8, rax
    add r8, rdx
    jc .overflow
    mov r9, SHA256_MAX_BYTES
    cmp r8, r9
    ja .overflow
    mov [rdi + sha256_ctx.total_bytes], r8

    mov r12, rdi                    ; r12 = ctx
    mov r13, rsi                    ; r13 = data
    mov r14, rdx                    ; r14 = remaining len

    ; If partial buffer has existing bytes, fill to 64 first
    mov r15, [r12 + sha256_ctx.buf_len]
    test r15, r15
    jz .full_blocks

    mov rbx, SHA256_BLOCK_SIZE
    sub rbx, r15                    ; rbx = space left in ctx->buf
    cmp r14, rbx
    jb .partial_only

    ; Copy rbx bytes to complete the 64-byte block
    lea rdi, [r12 + sha256_ctx.buf + r15]
    mov rsi, r13
    mov rdx, rbx
    call aegis_memcpy

    add r13, rbx
    sub r14, rbx
    mov qword [r12 + sha256_ctx.buf_len], 0

    mov rdi, r12
    lea rsi, [r12 + sha256_ctx.buf]
    call sha256_compress_block
    test rax, rax
    js .err_out

.full_blocks:
    cmp r14, SHA256_BLOCK_SIZE
    jb .trailing

    mov rbx, r14
    shr rbx, 6                      ; num_blocks = len / 64
    mov rdi, r12
    mov rsi, r13
    mov rdx, rbx
    call sha256_compress_blocks
    test rax, rax
    js .err_out

    shl rbx, 6
    add r13, rbx
    sub r14, rbx

.trailing:
    test r14, r14
    jz .ok

    lea rdi, [r12 + sha256_ctx.buf]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    mov [r12 + sha256_ctx.buf_len], r14
    jmp .ok

.partial_only:
    lea rdi, [r12 + sha256_ctx.buf + r15]
    mov rsi, r13
    mov rdx, r14
    call aegis_memcpy
    add r15, r14
    mov [r12 + sha256_ctx.buf_len], r15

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
; sha256_final(rdi = sha256_ctx* ctx, rsi = uint8_t out32[32]) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Finalizes SHA-256 with FIPS 180-4 0x80 + zero-padding + 64-bit
;            big-endian bit length (handling mod 64 >= 56 two-block padding),
;            writes 32-byte big-endian digest, and zeroizes ctx.
; Inputs:    rdi = pointer to sha256_ctx
;            rsi = pointer to 32-byte output buffer
; Return:    rax = AEGIS_OK (0), or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_final:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov r12, rdi                    ; r12 = ctx
    mov r13, rsi                    ; r13 = out32

    mov r14, [r12 + sha256_ctx.buf_len]
    ; Defensive clamp
    cmp r14, SHA256_BLOCK_SIZE
    jae .inval

    ; Append 0x80 marker byte
    mov byte [r12 + sha256_ctx.buf + r14], 0x80
    inc r14

    ; If buf_len + 1 > 56, zero-fill remainder, compress, and start second block
    cmp r14, SHA256_PAD_BOUNDARY
    jbe .pad_last_block

    lea rdi, [r12 + sha256_ctx.buf + r14]
    xor esi, esi
    mov rdx, SHA256_BLOCK_SIZE
    sub rdx, r14
    call aegis_memset

    mov rdi, r12
    lea rsi, [r12 + sha256_ctx.buf]
    call sha256_compress_block
    test rax, rax
    js .err_out
    xor r14, r14

.pad_last_block:
    ; Zero-fill [r14 .. 55]
    mov rdx, SHA256_PAD_BOUNDARY
    sub rdx, r14
    jz .write_bitlen
    lea rdi, [r12 + sha256_ctx.buf + r14]
    xor esi, esi
    call aegis_memset

.write_bitlen:
    mov rax, [r12 + sha256_ctx.total_bytes]
    shl rax, 3                      ; bit length = total_bytes * 8
    bswap rax
    mov [r12 + sha256_ctx.buf + SHA256_PAD_BOUNDARY], rax

    mov rdi, r12
    lea rsi, [r12 + sha256_ctx.buf]
    call sha256_compress_block
    test rax, rax
    js .err_out

    ; Emit 8 big-endian 32-bit words to out32
    xor rcx, rcx
.emit_loop:
    mov eax, [r12 + sha256_ctx.state + rcx * 4]
    bswap eax
    mov [r13 + rcx * 4], eax
    inc rcx
    cmp rcx, SHA256_STATE_WORDS
    jb .emit_loop

    ; Zeroize context before returning
    mov rdi, r12
    mov rsi, SHA256_CTX_SIZE
    call crypto_zeroize

    xor eax, eax
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
.err_out:
    CH_EPILOGUE 0

; ============================================================================
; sha256_hash(rdi = data, rsi = len, rdx = out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   One-shot SHA-256 digest computation.
; Inputs:    rdi = input data pointer (may be NULL if len == 0)
;            rsi = input length in bytes
;            rdx = output 32-byte digest buffer
; Return:    rax = AEGIS_OK (0) or negative error code
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 112 (sha256_ctx)
; ============================================================================
sha256_hash:
    CH_PROLOGUE SHA256_CTX_SIZE
    test rdx, rdx
    jz .inval
    test rsi, rsi
    jz .args_ok
    test rdi, rdi
    jz .inval

.args_ok:
    mov r12, rdi                    ; data
    mov r13, rsi                    ; len
    mov r14, rdx                    ; out32

    lea rdi, [rbp + 0]
    call sha256_init
    test rax, rax
    js .err_out

    lea rdi, [rbp + 0]
    mov rsi, r12
    mov rdx, r13
    call sha256_update
    test rax, rax
    js .err_out

    lea rdi, [rbp + 0]
    mov rsi, r14
    call sha256_final
    CH_EPILOGUE SHA256_CTX_SIZE

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE SHA256_CTX_SIZE

.err_out:
    mov r15, rax
    lea rdi, [rbp + 0]
    call sha256_zeroize
    mov rax, r15
    CH_EPILOGUE SHA256_CTX_SIZE

; ============================================================================
; sha256_clone(rdi = sha256_ctx* dst, rsi = const sha256_ctx* src)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Copies full SHA-256 state for TLS 1.3 transcript snapshots.
; Inputs:    rdi = destination sha256_ctx
;            rsi = source sha256_ctx
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, xmm0..xmm6 (flags)
; Stack:     CH_PROLOGUE_SSE 0
; ============================================================================
sha256_clone:
    CH_PROLOGUE_SSE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    ; Copy 112 bytes (7 * 16 bytes) via SSE2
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
; sha256_zeroize(rdi = sha256_ctx* ctx) -> rax = AEGIS_OK
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes a sha256_ctx structure.
; Inputs:    rdi = pointer to sha256_ctx
; Return:    rax = AEGIS_OK (0)
; Clobbers:  rax, rcx (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_zeroize:
    CH_PROLOGUE 0
    mov rsi, SHA256_CTX_SIZE
    call crypto_zeroize
    CH_EPILOGUE 0

; ============================================================================
; sha256_hash_buf(rdi = const aegis_buf* buf, rsi = out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes SHA-256 over the active bytes [0..len) of an aegis_buf.
; Inputs:    rdi = pointer to aegis_buf
;            rsi = pointer to 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_hash_buf:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rdx, rsi                    ; out32
    mov rsi, [rdi + aegis_buf.len]
    mov rdi, [rdi + aegis_buf.ptr]
    call sha256_hash
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; sha256_hash_slice(rdi = const aegis_slice* slice, rsi = out32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes SHA-256 over an aegis_slice.
; Inputs:    rdi = pointer to aegis_slice
;            rsi = pointer to 32-byte output buffer
; Return:    rax = AEGIS_OK (0) or negative error
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_hash_slice:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rdx, rsi                    ; out32
    mov rsi, [rdi + aegis_slice.len]
    mov rdi, [rdi + aegis_slice.ptr]
    call sha256_hash
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0

; ============================================================================
; sha256_update_slice(rdi = sha256_ctx* ctx, rsi = const aegis_slice* slice)
;   -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Feeds an aegis_slice into a streaming SHA-256 context.
; Inputs:    rdi = pointer to sha256_ctx
;            rsi = pointer to aegis_slice
; Return:    rax = AEGIS_OK (0) or negative error
; Clobbers:  rax, rcx, rdx, r8..r11 (flags)
; Stack:     CH_PROLOGUE 0
; ============================================================================
sha256_update_slice:
    CH_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval

    mov rdx, [rsi + aegis_slice.len]
    mov rsi, [rsi + aegis_slice.ptr]
    call sha256_update
    CH_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    CH_EPILOGUE 0
