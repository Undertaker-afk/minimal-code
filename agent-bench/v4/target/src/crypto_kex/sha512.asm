; ============================================================================
; src/crypto_kex/sha512.asm — Self-Contained FIPS 180-4 SHA-512
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Purpose:
;   Provides streaming (init/update/final) and one-shot SHA-512 for Ed25519
;   key derivation, nonce generation, and challenge hashing inside crypto_kex.
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "crypto_kex.inc"

extern aegis_memcpy
extern aegis_memset
extern aegis_zeroize

section .rodata
    align 16
_sha512_iv:
    dq 0x6a09e667f3bcc908, 0xbb67ae8584caa73b
    dq 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1
    dq 0x510e527fade682d1, 0x9b05688c2b3e6c1f
    dq 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179

    align 16
_sha512_k:
    dq 0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc
    dq 0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118
    dq 0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2
    dq 0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694
    dq 0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65
    dq 0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5
    dq 0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4
    dq 0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70
    dq 0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df
    dq 0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b
    dq 0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30
    dq 0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8
    dq 0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8
    dq 0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3
    dq 0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec
    dq 0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b
    dq 0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178
    dq 0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b
    dq 0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c
    dq 0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817

section .text
global kex_sha512_init
global kex_sha512_compress
global kex_sha512_update
global kex_sha512_final
global kex_sha512_hash
global kex_sha512_zeroize

; ============================================================================
; kex_sha512_init(rdi=ctx) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Initializes streaming SHA-512 context with FIPS 180-4 IV.
; Inputs:    rdi = kex_sha512_ctx* ctx
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rsi
; Stack:     Leaf (0 bytes)
; ============================================================================
kex_sha512_init:
    test rdi, rdi
    jz .err
    lea rsi, [rel _sha512_iv]
    xor ecx, ecx
.iv_loop:
    mov rax, [rsi + rcx*8]
    mov [rdi + kex_sha512_ctx.state + rcx*8], rax
    inc ecx
    cmp ecx, 8
    jl .iv_loop

    xor eax, eax
    mov [rdi + kex_sha512_ctx.count_lo], rax
    mov [rdi + kex_sha512_ctx.count_hi], rax
    mov [rdi + kex_sha512_ctx.buflen], rax
    mov [rdi + kex_sha512_ctx.pad], rax
    ret
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; kex_sha512_compress(rdi=state8, rsi=block128)
; ----------------------------------------------------------------------------
; Purpose:   Compresses one 128-byte block into 8-qword SHA-512 state.
; Inputs:    rdi = uint64_t state[8], rsi = const uint8_t block[128]
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_SHA512_BLK (768 bytes)
;   [rbp +   0 .. 639] : W[80] (640B)
;   [rbp + 640 .. 703] : a..h (64B)
;   [rbp + 704]        : state8 ptr (8B)
; ============================================================================
kex_sha512_compress:
    FN_PROLOGUE KEX_FRAME_SHA512_BLK
    mov [rbp + 704], rdi

    ; Load W[0..15] big-endian
    xor ecx, ecx
.load_w:
    mov rax, [rsi + rcx*8]
    bswap rax
    mov [rbp + rcx*8], rax
    inc ecx
    cmp ecx, 16
    jl .load_w

    ; Expand W[16..79]
.expand_w:
    ; s0 = ror(W[t-15], 1) ^ ror(W[t-15], 8) ^ (W[t-15] >> 7)
    mov rax, [rbp + rcx*8 - 15*8]
    mov r8, rax
    ror r8, 1
    mov r9, rax
    ror r9, 8
    shr rax, 7
    xor r8, r9
    xor r8, rax                 ; r8 = s0

    ; s1 = ror(W[t-2], 19) ^ ror(W[t-2], 61) ^ (W[t-2] >> 6)
    mov rax, [rbp + rcx*8 - 2*8]
    mov r9, rax
    ror r9, 19
    mov r10, rax
    ror r10, 61
    shr rax, 6
    xor r9, r10
    xor r9, rax                 ; r9 = s1

    ; W[t] = W[t-16] + s0 + W[t-7] + s1
    mov rax, [rbp + rcx*8 - 16*8]
    add rax, r8
    add rax, [rbp + rcx*8 - 7*8]
    add rax, r9
    mov [rbp + rcx*8], rax

    inc ecx
    cmp ecx, 80
    jl .expand_w

    ; Copy state[0..7] to a..h at [rbp + 640 .. 696]
    xor ecx, ecx
.copy_in:
    mov rax, [rdi + rcx*8]
    mov [rbp + 640 + rcx*8], rax
    inc ecx
    cmp ecx, 8
    jl .copy_in

    ; 80 compression rounds
    lea rbx, [rel _sha512_k]
    xor ecx, ecx
.round_loop:
    ; S1 = ror(e, 14) ^ ror(e, 18) ^ ror(e, 41)
    mov r8, [rbp + 640 + 4*8]   ; e
    mov r9, r8
    ror r9, 14
    mov r10, r8
    ror r10, 18
    mov r11, r8
    ror r11, 41
    xor r9, r10
    xor r9, r11                 ; r9 = S1

    ; ch = (e & f) ^ ((~e) & g)
    mov r10, [rbp + 640 + 5*8]  ; f
    mov r11, [rbp + 640 + 6*8]  ; g
    and r10, r8
    not r8
    and r8, r11
    xor r10, r8                 ; r10 = ch

    ; temp1 = h + S1 + ch + K[t] + W[t]
    mov r12, [rbp + 640 + 7*8]  ; h
    add r12, r9
    add r12, r10
    add r12, [rbx + rcx*8]
    add r12, [rbp + rcx*8]      ; r12 = temp1

    ; S0 = ror(a, 28) ^ ror(a, 34) ^ ror(a, 39)
    mov r8, [rbp + 640 + 0*8]   ; a
    mov r9, r8
    ror r9, 28
    mov r10, r8
    ror r10, 34
    mov r11, r8
    ror r11, 39
    xor r9, r10
    xor r9, r11                 ; r9 = S0

    ; maj = (a & b) ^ (a & c) ^ (b & c)
    mov r10, [rbp + 640 + 1*8]  ; b
    mov r11, [rbp + 640 + 2*8]  ; c
    mov r13, r8
    and r13, r10                ; a & b
    mov r14, r8
    and r14, r11                ; a & c
    and r10, r11                ; b & c
    xor r13, r14
    xor r13, r10                ; r13 = maj

    ; temp2 = S0 + maj
    add r13, r9                 ; r13 = temp2

    ; Shift h=g, g=f, f=e, e=d+temp1, d=c, c=b, b=a, a=temp1+temp2
    mov rax, [rbp + 640 + 6*8]
    mov [rbp + 640 + 7*8], rax  ; h = g
    mov rax, [rbp + 640 + 5*8]
    mov [rbp + 640 + 6*8], rax  ; g = f
    mov rax, [rbp + 640 + 4*8]
    mov [rbp + 640 + 5*8], rax  ; f = e
    mov rax, [rbp + 640 + 3*8]
    add rax, r12
    mov [rbp + 640 + 4*8], rax  ; e = d + temp1
    mov rax, [rbp + 640 + 2*8]
    mov [rbp + 640 + 3*8], rax  ; d = c
    mov rax, [rbp + 640 + 1*8]
    mov [rbp + 640 + 2*8], rax  ; c = b
    mov [rbp + 640 + 0*8], r8   ; wait: r8 still holds old 'a'
    mov [rbp + 640 + 1*8], r8   ; b = old a
    add r12, r13
    mov [rbp + 640 + 0*8], r12  ; a = temp1 + temp2

    inc ecx
    cmp ecx, 80
    jl .round_loop

    ; Add working state back to state[0..7]
    mov rdi, [rbp + 704]
    xor ecx, ecx
.add_out:
    mov rax, [rbp + 640 + rcx*8]
    add [rdi + rcx*8], rax
    inc ecx
    cmp ecx, 8
    jl .add_out

    ; Zeroize W[0..79] + a..h (88 qwords)
    KEX_ZERO_STACK_QWORDS 0, 88

    FN_EPILOGUE KEX_FRAME_SHA512_BLK

; ============================================================================
; kex_sha512_update(rdi=ctx, rsi=data, rdx=len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Feeds `len` bytes into streaming SHA-512 context.
; Inputs:    rdi = kex_sha512_ctx* ctx, rsi = const uint8_t* data, rdx = size_t len
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
kex_sha512_update:
    test rdi, rdi
    jz .err
    test rdx, rdx
    jz .ok_zero
    test rsi, rsi
    jz .err

    FN_PROLOGUE 0
    mov rbx, rdi                ; ctx
    mov r12, rsi                ; data
    mov r13, rdx                ; len

    ; count += len (128-bit)
    add [rbx + kex_sha512_ctx.count_lo], r13
    adc qword [rbx + kex_sha512_ctx.count_hi], 0

    mov r14, [rbx + kex_sha512_ctx.buflen]
    test r14, r14
    jz .full_blocks

    ; Space left in buf = 128 - buflen
    mov r15, 128
    sub r15, r14
    cmp r13, r15
    jb .copy_tail               ; len < space: just append to buf

    ; Fill buf to 128 bytes and compress
    lea rdi, [rbx + kex_sha512_ctx.buf + r14]
    mov rsi, r12
    mov rdx, r15
    call aegis_memcpy

    lea rdi, [rbx + kex_sha512_ctx.state]
    lea rsi, [rbx + kex_sha512_ctx.buf]
    call kex_sha512_compress

    mov qword [rbx + kex_sha512_ctx.buflen], 0
    add r12, r15
    sub r13, r15

.full_blocks:
    cmp r13, 128
    jb .tail_check
    lea rdi, [rbx + kex_sha512_ctx.state]
    mov rsi, r12
    call kex_sha512_compress
    add r12, 128
    sub r13, 128
    jmp .full_blocks

.tail_check:
    test r13, r13
    jz .done
    xor r14d, r14d
.copy_tail:
    lea rdi, [rbx + kex_sha512_ctx.buf + r14]
    mov rsi, r12
    mov rdx, r13
    call aegis_memcpy
    add [rbx + kex_sha512_ctx.buflen], r13

.done:
    xor eax, eax
    FN_EPILOGUE 0

.ok_zero:
    xor eax, eax
    ret
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; kex_sha512_final(rdi=ctx, rsi=out64) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Finalizes SHA-512 padding and writes 64-byte big-endian digest.
; Inputs:    rdi = kex_sha512_ctx* ctx, rsi = uint8_t out[64]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
kex_sha512_final:
    test rdi, rdi
    jz .err
    test rsi, rsi
    jz .err

    FN_PROLOGUE 0
    mov rbx, rdi                ; ctx
    mov r12, rsi                ; out64

    ; Compute 128-bit bit length: (count_hi:count_lo) << 3
    mov r13, [rbx + kex_sha512_ctx.count_lo]
    mov r14, [rbx + kex_sha512_ctx.count_hi]
    shld r14, r13, 3
    shl r13, 3

    mov r15, [rbx + kex_sha512_ctx.buflen]
    mov byte [rbx + kex_sha512_ctx.buf + r15], 0x80
    inc r15

    cmp r15, 112
    jbe .pad_last

    ; Zero remainder of current block and compress
    lea rdi, [rbx + kex_sha512_ctx.buf + r15]
    xor esi, esi
    mov rdx, 128
    sub rdx, r15
    call aegis_memset

    lea rdi, [rbx + kex_sha512_ctx.state]
    lea rsi, [rbx + kex_sha512_ctx.buf]
    call kex_sha512_compress
    xor r15d, r15d

.pad_last:
    lea rdi, [rbx + kex_sha512_ctx.buf + r15]
    xor esi, esi
    mov rdx, 112
    sub rdx, r15
    call aegis_memset

    bswap r14
    bswap r13
    mov [rbx + kex_sha512_ctx.buf + 112], r14
    mov [rbx + kex_sha512_ctx.buf + 120], r13

    lea rdi, [rbx + kex_sha512_ctx.state]
    lea rsi, [rbx + kex_sha512_ctx.buf]
    call kex_sha512_compress

    ; Write 8 big-endian qwords to out64
    xor ecx, ecx
.out_loop:
    mov rax, [rbx + kex_sha512_ctx.state + rcx*8]
    bswap rax
    mov [r12 + rcx*8], rax
    inc ecx
    cmp ecx, 8
    jl .out_loop

    xor eax, eax
    FN_EPILOGUE 0
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; kex_sha512_zeroize(rdi=ctx)
; ----------------------------------------------------------------------------
; Purpose:   Securely wipes SHA-512 context buffer and state.
; Inputs:    rdi = kex_sha512_ctx* ctx
; Return:    None (void)
; Clobbers:  rax, rcx, rsi
; Stack:     Leaf / tail-call
; ============================================================================
kex_sha512_zeroize:
    test rdi, rdi
    jz .done
    mov rsi, KEX_SHA512_CTX_SIZE
    jmp aegis_zeroize
.done:
    ret

; ============================================================================
; kex_sha512_hash(rdi=data, rsi=len, rdx=out64) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   One-shot SHA-512 over `data[0..len)` into `out64`.
; Inputs:    rdi = const uint8_t* data, rsi = size_t len, rdx = uint8_t out[64]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 224 (kex_sha512_ctx)
; ============================================================================
kex_sha512_hash:
    test rdx, rdx
    jz .err
    test rsi, rsi
    jz .len_ok
    test rdi, rdi
    jz .err
.len_ok:
    FN_PROLOGUE KEX_SHA512_CTX_SIZE
    mov rbx, rdi                ; data
    mov r12, rsi                ; len
    mov r13, rdx                ; out64

    lea rdi, [rbp + 0]
    call kex_sha512_init

    lea rdi, [rbp + 0]
    mov rsi, rbx
    mov rdx, r12
    call kex_sha512_update

    lea rdi, [rbp + 0]
    mov rsi, r13
    call kex_sha512_final

    lea rdi, [rbp + 0]
    call kex_sha512_zeroize

    xor eax, eax
    FN_EPILOGUE KEX_SHA512_CTX_SIZE
.err:
    mov rax, AEGIS_ERR_INVAL
    ret
