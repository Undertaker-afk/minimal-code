; ============================================================================
; src/crypto_aead/chacha20.asm — RFC 8439 ChaCha20 Stream Cipher (x86-64+SSE2)
; ============================================================================
; Implements RFC 8439 Section 2.3 & 2.4 ChaCha20 block function and stream XOR:
;   - chacha20_block_scalar : Pure GPR 20-round block generator (reference)
;   - chacha20_block_sse2   : SSE2 4-lane parallel 20-round block generator
;   - chacha20_block        : Default block entrypoint (SSE2)
;   - chacha20_xor_stream   : One-shot stream XOR with 32-bit counter overflow
;                             guard and unaligned tail handling
;   - chacha20_ctx_init     : Initialize streaming aegis_chacha_ctx
;   - chacha20_ctx_seek     : Reposition 32-bit block counter in context
;   - chacha20_ctx_xor      : Streaming byte-granular XOR across arbitrary chunks
;   - chacha20_ctx_zeroize  : Zeroize keystream and state in aegis_chacha_ctx
;
; All secret stack buffers and XMM registers are zeroized before return.
; ============================================================================
default rel

%define CRYPTO_AEAD_NO_EXTERNS
%include "abi.inc"
%include "crypto_aead.inc"

section .rodata
    align 16
; RFC 8439 ChaCha20 sigma constant: "expand 32-byte k" in little-endian dwords
_chacha20_sigma:
    dd 0x61707865, 0x3320646e, 0x79622d32, 0x6b206574

section .text
global chacha20_block_scalar
global chacha20_block_sse2
global chacha20_block
global chacha20_xor_stream
global chacha20_ctx_init
global chacha20_ctx_seek
global chacha20_ctx_xor
global chacha20_ctx_zeroize

; ----------------------------------------------------------------------------
; Internal macro: CHACHA_QR_SCALAR a, b, c, d (32-bit GPRs)
;   Performs one ChaCha20 quarter-round on 4 32-bit registers:
;     a += b; d ^= a; d = rol(d, 16)
;     c += d; b ^= c; b = rol(b, 12)
;     a += b; d ^= a; d = rol(d, 8)
;     c += d; b ^= c; b = rol(b, 7)
; ----------------------------------------------------------------------------
%macro CHACHA_QR_SCALAR 4
    add %1, %2
    xor %4, %1
    rol %4, 16
    add %3, %4
    xor %2, %3
    rol %2, 12
    add %1, %2
    xor %4, %1
    rol %4, 8
    add %3, %4
    xor %2, %3
    rol %2, 7
%endmacro

; ----------------------------------------------------------------------------
; Internal macro: CHACHA_SSE2_QR_ROWS row0, row1, row2, row3, tmp
;   Performs 4 parallel ChaCha20 quarter-rounds across 4 XMM row vectors.
; ----------------------------------------------------------------------------
%macro CHACHA_SSE2_QR_ROWS 5
    paddd   %1, %2                  ; a += b
    pxor    %4, %1                  ; d ^= a
    movdqa  %5, %4
    pslld   %4, 16
    psrld   %5, 16
    por     %4, %5                  ; d = rol32(d, 16)

    paddd   %3, %4                  ; c += d
    pxor    %2, %3                  ; b ^= c
    movdqa  %5, %2
    pslld   %2, 12
    psrld   %5, 20
    por     %2, %5                  ; b = rol32(b, 12)

    paddd   %1, %2                  ; a += b
    pxor    %4, %1                  ; d ^= a
    movdqa  %5, %4
    pslld   %4, 8
    psrld   %5, 24
    por     %4, %5                  ; d = rol32(d, 8)

    paddd   %3, %4                  ; c += d
    pxor    %2, %3                  ; b ^= c
    movdqa  %5, %2
    pslld   %2, 7
    psrld   %5, 25
    por     %2, %5                  ; b = rol32(b, 7)
%endmacro

; ============================================================================
; _chacha20_scalar_core(rdi=state16_inout*, rsi=init16_in*)
; ----------------------------------------------------------------------------
; Internal helper: executes 20 scalar ChaCha20 rounds on [rdi] (64 bytes) and
; adds initial state [rsi] (64 bytes) back into [rdi].
; ============================================================================
_chacha20_scalar_core:
    FN_PROLOGUE 0
    mov r14, rdi                    ; working state ptr
    mov r15, rsi                    ; initial state ptr
    mov ecx, CHACHA20_DOUBLE_ROUNDS

.round_loop:
    ; Column 0: (0, 4, 8, 12)
    mov eax,  [r14 + 0*4]
    mov ebx,  [r14 + 4*4]
    mov edx,  [r14 + 8*4]
    mov r8d,  [r14 + 12*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 0*4],  eax
    mov [r14 + 4*4],  ebx
    mov [r14 + 8*4],  edx
    mov [r14 + 12*4], r8d

    ; Column 1: (1, 5, 9, 13)
    mov eax,  [r14 + 1*4]
    mov ebx,  [r14 + 5*4]
    mov edx,  [r14 + 9*4]
    mov r8d,  [r14 + 13*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 1*4],  eax
    mov [r14 + 5*4],  ebx
    mov [r14 + 9*4],  edx
    mov [r14 + 13*4], r8d

    ; Column 2: (2, 6, 10, 14)
    mov eax,  [r14 + 2*4]
    mov ebx,  [r14 + 6*4]
    mov edx,  [r14 + 10*4]
    mov r8d,  [r14 + 14*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 2*4],  eax
    mov [r14 + 6*4],  ebx
    mov [r14 + 10*4], edx
    mov [r14 + 14*4], r8d

    ; Column 3: (3, 7, 11, 15)
    mov eax,  [r14 + 3*4]
    mov ebx,  [r14 + 7*4]
    mov edx,  [r14 + 11*4]
    mov r8d,  [r14 + 15*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 3*4],  eax
    mov [r14 + 7*4],  ebx
    mov [r14 + 11*4], edx
    mov [r14 + 15*4], r8d

    ; Diagonal 0: (0, 5, 10, 15)
    mov eax,  [r14 + 0*4]
    mov ebx,  [r14 + 5*4]
    mov edx,  [r14 + 10*4]
    mov r8d,  [r14 + 15*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 0*4],  eax
    mov [r14 + 5*4],  ebx
    mov [r14 + 10*4], edx
    mov [r14 + 15*4], r8d

    ; Diagonal 1: (1, 6, 11, 12)
    mov eax,  [r14 + 1*4]
    mov ebx,  [r14 + 6*4]
    mov edx,  [r14 + 11*4]
    mov r8d,  [r14 + 12*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 1*4],  eax
    mov [r14 + 6*4],  ebx
    mov [r14 + 11*4], edx
    mov [r14 + 12*4], r8d

    ; Diagonal 2: (2, 7, 8, 13)
    mov eax,  [r14 + 2*4]
    mov ebx,  [r14 + 7*4]
    mov edx,  [r14 + 8*4]
    mov r8d,  [r14 + 13*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 2*4],  eax
    mov [r14 + 7*4],  ebx
    mov [r14 + 8*4],  edx
    mov [r14 + 13*4], r8d

    ; Diagonal 3: (3, 4, 9, 14)
    mov eax,  [r14 + 3*4]
    mov ebx,  [r14 + 4*4]
    mov edx,  [r14 + 9*4]
    mov r8d,  [r14 + 14*4]
    CHACHA_QR_SCALAR eax, ebx, edx, r8d
    mov [r14 + 3*4],  eax
    mov [r14 + 4*4],  ebx
    mov [r14 + 9*4],  edx
    mov [r14 + 14*4], r8d

    dec ecx
    jnz .round_loop

    ; Feed-forward: working[i] += initial[i] (32-bit wordwise)
    xor ecx, ecx
.add_loop:
    mov eax, [r14 + rcx*4]
    add eax, [r15 + rcx*4]
    mov [r14 + rcx*4], eax
    inc ecx
    cmp ecx, CHACHA20_STATE_WORDS
    jl .add_loop

    FN_EPILOGUE 0

; ============================================================================
; chacha20_block_scalar(rdi=key32, esi=counter, rdx=nonce12, rcx=out64)
; ----------------------------------------------------------------------------
; Purpose   : Generate one 64-byte ChaCha20 keystream block using scalar GPRs.
; Inputs    : rdi = const uint8_t key[32]
;             esi = uint32_t counter
;             rdx = const uint8_t nonce[12]
;             rcx = uint8_t out[64]
; Return    : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 128 (64B initial state + 64B working state).
; ============================================================================
chacha20_block_scalar:
    FN_PROLOGUE 128
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rcx                    ; r12 = out64

    ; Build initial state at [rbp + 0..63]
    lea r8, [rel _chacha20_sigma]
    mov rax, [r8 + 0]
    mov [rbp + 0], rax
    mov rax, [r8 + 8]
    mov [rbp + 8], rax

    ; Copy 32-byte key into state[4..11]
    mov rax, [rdi + 0]
    mov [rbp + 16], rax
    mov rax, [rdi + 8]
    mov [rbp + 24], rax
    mov rax, [rdi + 16]
    mov [rbp + 32], rax
    mov rax, [rdi + 24]
    mov [rbp + 40], rax

    ; state[12] = counter, state[13..15] = nonce12
    mov [rbp + 48], esi
    mov eax, [rdx + 0]
    mov [rbp + 52], eax
    mov rax, [rdx + 4]
    mov [rbp + 56], rax

    ; Copy initial state -> working state [rbp + 64..127]
    xor ecx, ecx
.copy_init:
    mov rax, [rbp + rcx*8]
    mov [rbp + 64 + rcx*8], rax
    inc ecx
    cmp ecx, 8
    jl .copy_init

    ; Run scalar 20-round core
    lea rdi, [rbp + 64]
    lea rsi, [rbp + 0]
    call _chacha20_scalar_core

    ; Copy 64-byte result to out64
    mov rdi, r12
    lea rsi, [rbp + 64]
    mov rdx, CHACHA20_BLOCK_LEN
    call aegis_memcpy

    ; Zeroize stack state
    mov rdi, rbp
    mov rsi, 128
    call aegis_zeroize

    xor eax, eax
    FN_EPILOGUE 128

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 128

; ============================================================================
; chacha20_block_sse2(rdi=key32, esi=counter, rdx=nonce12, rcx=out64)
; ----------------------------------------------------------------------------
; Purpose   : Generate one 64-byte ChaCha20 keystream block using SSE2 4-lane
;             SIMD row operations.
; Inputs    : rdi = const uint8_t key[32]
;             esi = uint32_t counter
;             rdx = const uint8_t nonce[12]
;             rcx = uint8_t out[64]
; Return    : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1).
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm5.
; Stack     : FN_PROLOGUE 16 + WIN64_SAVE_XMM6_15.
; ============================================================================
chacha20_block_sse2:
    FN_PROLOGUE 16
    WIN64_SAVE_XMM6_15

    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    ; Load initial 4x4 state rows into xmm8..xmm11
    movdqu xmm8, [rel _chacha20_sigma]
    movdqu xmm9, [rdi + 0]
    movdqu xmm10, [rdi + 16]

    ; Build row 3 = [counter, nonce[0..3], nonce[4..7], nonce[8..11]]
    mov [rbp + 0], esi
    mov eax, [rdx + 0]
    mov [rbp + 4], eax
    mov rax, [rdx + 4]
    mov [rbp + 8], rax
    movdqu xmm11, [rbp]

    ; Working copy in xmm0..xmm3
    movdqa xmm0, xmm8
    movdqa xmm1, xmm9
    movdqa xmm2, xmm10
    movdqa xmm3, xmm11

    mov eax, CHACHA20_DOUBLE_ROUNDS
.sse2_loop:
    ; Column quarter-rounds (4 lanes in parallel)
    CHACHA_SSE2_QR_ROWS xmm0, xmm1, xmm2, xmm3, xmm4

    ; Rotate rows to align diagonals into columns:
    ;   row1 <<<= 1 word (0x39), row2 <<<= 2 words (0x4E), row3 <<<= 3 words (0x93)
    pshufd xmm1, xmm1, 0x39
    pshufd xmm2, xmm2, 0x4E
    pshufd xmm3, xmm3, 0x93

    ; Diagonal quarter-rounds
    CHACHA_SSE2_QR_ROWS xmm0, xmm1, xmm2, xmm3, xmm4

    ; Unrotate rows back to matrix order
    pshufd xmm1, xmm1, 0x93
    pshufd xmm2, xmm2, 0x4E
    pshufd xmm3, xmm3, 0x39

    dec eax
    jnz .sse2_loop

    ; Feed-forward initial state
    paddd xmm0, xmm8
    paddd xmm1, xmm9
    paddd xmm2, xmm10
    paddd xmm3, xmm11

    ; Store 64-byte keystream block (unaligned-safe)
    movdqu [rcx + 0],  xmm0
    movdqu [rcx + 16], xmm1
    movdqu [rcx + 32], xmm2
    movdqu [rcx + 48], xmm3

    ; Scrub key material from XMM registers and stack scratch
    pxor xmm0, xmm0
    pxor xmm1, xmm1
    pxor xmm2, xmm2
    pxor xmm3, xmm3
    pxor xmm4, xmm4
    pxor xmm8, xmm8
    pxor xmm9, xmm9
    pxor xmm10, xmm10
    pxor xmm11, xmm11
    mov qword [rbp + 0], 0
    mov qword [rbp + 8], 0

    xor eax, eax
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 16

; ============================================================================
; chacha20_block(rdi=key32, esi=counter, rdx=nonce12, rcx=out64) -> status
; ----------------------------------------------------------------------------
; Purpose   : Canonical ChaCha20 block generator (dispatches to SSE2 path).
; Inputs    : Same as chacha20_block_sse2.
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; ============================================================================
chacha20_block:
    jmp chacha20_block_sse2

; ============================================================================
; chacha20_xor_stream(rdi=key32, esi=init_counter, rdx=nonce12,
;                     rcx=in_ptr, r8=out_ptr, r9=len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Encrypt or decrypt `len` bytes using ChaCha20 starting at
;             32-bit block counter `init_counter`. Guards against 32-bit
;             counter wraparound and handles arbitrary unaligned buffers/tails.
; Inputs    : rdi = const uint8_t key[32]
;             esi = uint32_t init_counter
;             rdx = const uint8_t nonce[12]
;             rcx = const uint8_t* in_ptr (nullable iff len == 0)
;             r8  = uint8_t* out_ptr (nullable iff len == 0)
;             r9  = size_t len
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_OVERFLOW.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm5.
; Stack     : FN_PROLOGUE 64 + WIN64_SAVE_XMM6_15.
; ============================================================================
chacha20_xor_stream:
    FN_PROLOGUE 64                  ; [rbp + 0..63] = keystream block scratch
    WIN64_SAVE_XMM6_15

    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    ; Zero-length input is a valid no-op
    test r9, r9
    jz .done_ok

    test rcx, rcx
    jz .inval
    test r8, r8
    jz .inval

    ; Check 32-bit block counter overflow:
    ;   blocks_needed = ((len - 1) >> 6) + 1
    ;   blocks_avail  = 0x100000000 - uint64(init_counter)
    mov rax, r9
    dec rax
    shr rax, 6
    inc rax                         ; rax = blocks_needed >= 1

    mov r10d, esi                   ; zero-extend init_counter to r10
    mov r11, 0x100000000
    sub r11, r10                    ; r11 = remaining blocks before wrap
    cmp rax, r11
    ja .overflow

    ; Preserve arguments in callee-saved registers
    mov r12, rdi                    ; key32
    mov r13d, esi                   ; current block counter
    mov r14, rdx                    ; nonce12
    mov r15, r9                     ; remaining bytes
    mov rbx, rcx                    ; in_ptr
    ; Save out_ptr in [rbp - ...] ? No, push/pop or use stack? We have no free callee-saved GPR.
    ; Wait: we can keep out_ptr in xmm12 (since WIN64_SAVE_XMM6_15 is active)!
    movq xmm12, r8                  ; out_ptr preserved in xmm12

.block_loop:
    cmp r15, CHACHA20_BLOCK_LEN
    jb .tail

    ; Generate keystream block directly into [rbp + 0..63]
    mov rdi, r12
    mov esi, r13d
    mov rdx, r14
    mov rcx, rbp
    call chacha20_block_sse2

    ; XOR 64 bytes with SSE2 (unaligned loads/stores)
    movq r8, xmm12
    movdqu xmm0, [rbx + 0]
    movdqu xmm1, [rbp + 0]
    pxor xmm0, xmm1
    movdqu [r8 + 0], xmm0

    movdqu xmm0, [rbx + 16]
    movdqu xmm1, [rbp + 16]
    pxor xmm0, xmm1
    movdqu [r8 + 16], xmm0

    movdqu xmm0, [rbx + 32]
    movdqu xmm1, [rbp + 32]
    pxor xmm0, xmm1
    movdqu [r8 + 32], xmm0

    movdqu xmm0, [rbx + 48]
    movdqu xmm1, [rbp + 48]
    pxor xmm0, xmm1
    movdqu [r8 + 48], xmm0

    add rbx, CHACHA20_BLOCK_LEN
    add r8, CHACHA20_BLOCK_LEN
    movq xmm12, r8
    inc r13d
    sub r15, CHACHA20_BLOCK_LEN
    jnz .block_loop
    jmp .scrub_and_ok

.tail:
    test r15, r15
    jz .scrub_and_ok

    ; Generate final keystream block for 1..63 byte tail
    mov rdi, r12
    mov esi, r13d
    mov rdx, r14
    mov rcx, rbp
    call chacha20_block_sse2

    movq r8, xmm12
    xor rcx, rcx
    ; Qword tail loop
.tail_qword:
    mov rax, r15
    sub rax, rcx
    cmp rax, 8
    jb .tail_byte
    mov r9, [rbx + rcx]
    xor r9, [rbp + rcx]
    mov [r8 + rcx], r9
    add rcx, 8
    jmp .tail_qword

.tail_byte:
    cmp rcx, r15
    jae .scrub_and_ok
    mov al, [rbx + rcx]
    xor al, [rbp + rcx]
    mov [r8 + rcx], al
    inc rcx
    jmp .tail_byte

.scrub_and_ok:
    pxor xmm0, xmm0
    pxor xmm1, xmm1
    pxor xmm12, xmm12
    mov rdi, rbp
    mov rsi, 64
    call aegis_zeroize

.done_ok:
    xor eax, eax
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 64

.inval:
    mov rax, AEGIS_ERR_INVAL
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 64

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    WIN64_RESTORE_XMM6_15
    FN_EPILOGUE 64

; ============================================================================
; chacha20_ctx_init(rdi=ctx*, rsi=key32, edx=counter, rcx=nonce12) -> status
; ----------------------------------------------------------------------------
; Purpose   : Initialize a streaming aegis_chacha_ctx for incremental XOR.
; Inputs    : rdi = aegis_chacha_ctx* ctx (208 bytes)
;             rsi = const uint8_t key[32]
;             edx = uint32_t initial_counter
;             rcx = const uint8_t nonce[12]
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
chacha20_ctx_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; key32
    mov r14d, edx                   ; counter
    mov r15, rcx                    ; nonce12

    mov rdi, r12
    mov rsi, AEGIS_CHACHA_CTX_SIZE
    call aegis_zeroize

    ; Populate 16-word state inside ctx
    lea r8, [rel _chacha20_sigma]
    mov rax, [r8 + 0]
    mov [r12 + aegis_chacha_ctx.state + 0], rax
    mov rax, [r8 + 8]
    mov [r12 + aegis_chacha_ctx.state + 8], rax

    lea rdi, [r12 + aegis_chacha_ctx.state + 16]
    mov rsi, r13
    mov rdx, CHACHA20_KEY_LEN
    call aegis_memcpy

    mov [r12 + aegis_chacha_ctx.state + 48], r14d
    mov eax, [r15 + 0]
    mov [r12 + aegis_chacha_ctx.state + 52], eax
    mov rax, [r15 + 4]
    mov [r12 + aegis_chacha_ctx.state + 56], rax

    ; Mark keystream cache empty (ks_offset = 64)
    mov qword [r12 + aegis_chacha_ctx.ks_offset], CHACHA20_BLOCK_LEN

    ; Remaining 32-bit blocks = 0x100000000 - uint64(counter)
    mov eax, r14d
    mov rdx, 0x100000000
    sub rdx, rax
    mov [r12 + aegis_chacha_ctx.blocks_rem], rdx

    mov qword [r12 + aegis_chacha_ctx.flags], (AEAD_FLAG_INITIALIZED | AEAD_FLAG_SSE2)

    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; chacha20_ctx_seek(rdi=ctx*, esi=counter) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Reset block counter in an initialized aegis_chacha_ctx and
;             invalidate the cached keystream block.
; Inputs    : rdi = aegis_chacha_ctx* ctx
;             esi = uint32_t new_counter
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, or AEGIS_ERR_BAD_STATE.
; Clobbered : rax, rdx.
; Stack     : Leaf function, no frame.
; ============================================================================
chacha20_ctx_seek:
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_chacha_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    mov [rdi + aegis_chacha_ctx.state + 48], esi
    mov qword [rdi + aegis_chacha_ctx.ks_offset], CHACHA20_BLOCK_LEN

    mov eax, esi
    mov rdx, 0x100000000
    sub rdx, rax
    mov [rdi + aegis_chacha_ctx.blocks_rem], rdx

    xor eax, eax
    ret

.inval:
    mov rax, AEGIS_ERR_INVAL
    ret
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    ret

; ============================================================================
; chacha20_ctx_xor(rdi=ctx*, rsi=in_ptr, rdx=out_ptr, rcx=len) -> status
; ----------------------------------------------------------------------------
; Purpose   : Streaming ChaCha20 XOR over arbitrary chunk sizes. Refills the
;             internal 64-byte keystream cache on demand and rejects requests
;             that would overflow the 32-bit block counter.
; Inputs    : rdi = aegis_chacha_ctx* ctx
;             rsi = const uint8_t* in_ptr
;             rdx = uint8_t* out_ptr
;             rcx = size_t len
; Return    : rax = AEGIS_OK, AEGIS_ERR_INVAL, AEGIS_ERR_BAD_STATE, or
;                   AEGIS_ERR_OVERFLOW.
; Clobbered : rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0..xmm5.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
chacha20_ctx_xor:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rax, [rdi + aegis_chacha_ctx.flags]
    test rax, AEAD_FLAG_INITIALIZED
    jz .bad_state

    test rcx, rcx
    jz .ok
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi                    ; ctx*
    mov r13, rsi                    ; in_ptr
    mov r14, rdx                    ; out_ptr
    mov r15, rcx                    ; remaining len

    ; Pre-check counter overflow against cached bytes + blocks_rem * 64
    mov rax, CHACHA20_BLOCK_LEN
    sub rax, [r12 + aegis_chacha_ctx.ks_offset]     ; cached bytes available
    cmp r15, rax
    jbe .loop                                       ; fits in cached block

    mov r8, r15
    sub r8, rax                                     ; bytes needing new blocks
    dec r8
    shr r8, 6
    inc r8                                          ; new blocks needed
    cmp r8, [r12 + aegis_chacha_ctx.blocks_rem]
    ja .overflow

.loop:
    test r15, r15
    jz .ok

    mov rbx, [r12 + aegis_chacha_ctx.ks_offset]
    cmp rbx, CHACHA20_BLOCK_LEN
    jb .consume_cached

    ; Generate next keystream block from ctx->state
    cmp qword [r12 + aegis_chacha_ctx.blocks_rem], 0
    je .overflow

    lea rdi, [r12 + aegis_chacha_ctx.state + 16]    ; key32
    mov esi, [r12 + aegis_chacha_ctx.state + 48]    ; counter
    lea rdx, [r12 + aegis_chacha_ctx.state + 52]    ; nonce12
    lea rcx, [r12 + aegis_chacha_ctx.keystream]     ; out64
    call chacha20_block_sse2

    inc dword [r12 + aegis_chacha_ctx.state + 48]
    dec qword [r12 + aegis_chacha_ctx.blocks_rem]
    xor ebx, ebx
    mov [r12 + aegis_chacha_ctx.ks_offset], rbx

.consume_cached:
    mov rax, CHACHA20_BLOCK_LEN
    sub rax, rbx                    ; avail in cache [1..64]
    cmp rax, r15
    jbe .chunk_len_ok
    mov rax, r15                    ; chunk = min(avail, remaining)
.chunk_len_ok:
    ; XOR `rax` bytes from keystream[rbx..]
    lea r8, [r12 + aegis_chacha_ctx.keystream]
    add r8, rbx
    xor rcx, rcx
.xor_qword:
    mov r9, rax
    sub r9, rcx
    cmp r9, 8
    jb .xor_byte
    mov r10, [r13 + rcx]
    xor r10, [r8 + rcx]
    mov [r14 + rcx], r10
    add rcx, 8
    jmp .xor_qword
.xor_byte:
    cmp rcx, rax
    jae .chunk_done
    mov r9b, [r13 + rcx]
    xor r9b, [r8 + rcx]
    mov [r14 + rcx], r9b
    inc rcx
    jmp .xor_byte

.chunk_done:
    add rbx, rax
    mov [r12 + aegis_chacha_ctx.ks_offset], rbx
    add r13, rax
    add r14, rax
    sub r15, rax
    jmp .loop

.ok:
    xor eax, eax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0

.overflow:
    mov rax, AEGIS_ERR_OVERFLOW
    FN_EPILOGUE 0

; ============================================================================
; chacha20_ctx_zeroize(rdi=ctx*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose   : Zeroize an aegis_chacha_ctx struct.
; Inputs    : rdi = aegis_chacha_ctx* ctx.
; Return    : rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbered : rax, rcx, rdi, rsi.
; Stack     : FN_PROLOGUE 0.
; ============================================================================
chacha20_ctx_zeroize:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov rsi, AEGIS_CHACHA_CTX_SIZE
    call aegis_zeroize
    xor eax, eax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
