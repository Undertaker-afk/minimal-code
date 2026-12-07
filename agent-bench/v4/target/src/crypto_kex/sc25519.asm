; ============================================================================
; src/crypto_kex/sc25519.asm — Scalar Arithmetic mod l (Ed25519 Group Order)
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Group Order:
;   l = 2^252 + 27742317777372353535851937790883648493
;     = 0x1000000000000000000000000000000014def9dea2f79cd65812631a5cf5d3ed
;
; Constant-Time Guarantee:
;   sc_reduce, sc_muladd, and sc_is_canonical are 100% branchless and
;   constant-time using 512-bit Barrett reduction.
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "crypto_kex.inc"

section .rodata
    align 16
_sc_l:
    dq SC_L0, SC_L1, SC_L2, SC_L3

    align 16
_sc_mu:
    dq SC_MU0, SC_MU1, SC_MU2, SC_MU3, SC_MU4

section .text
global sc_reduce
global sc_muladd
global sc_is_canonical

; ============================================================================
; sc_reduce(rdi=out32, rsi=in64) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Reduces a 64-byte little-endian integer modulo l using exact
;            512-bit Barrett reduction. `out32` may alias `in64`.
; Inputs:    rdi = uint8_t out[32], rsi = const uint8_t in[64]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_SC_REDUCE (192 bytes)
;   [rbp +   0 .. 103] : prod[13] (104B)
;   [rbp + 104 .. 135] : ql[4]    (32B)
;   [rbp + 136 .. 167] : x_lo[4]  (32B)
;   [rbp + 168]        : out32    (8B)
; ============================================================================
sc_reduce:
    test rdi, rdi
    jz .err
    test rsi, rsi
    jz .err

    FN_PROLOGUE KEX_FRAME_SC_REDUCE
    mov [rbp + 168], rdi

    ; Save low 32 bytes of input (in case out32 aliases in64)
    mov rax, [rsi + 0]
    mov [rbp + 136], rax
    mov rax, [rsi + 8]
    mov [rbp + 144], rax
    mov rax, [rsi + 16]
    mov [rbp + 152], rax
    mov rax, [rsi + 24]
    mov [rbp + 160], rax

    ; Zero prod[0..12] and ql[0..3] (17 qwords = 136 bytes)
    xor eax, eax
    mov ecx, 17
.zloop:
    mov [rbp + rcx*8 - 8], rax
    dec ecx
    jnz .zloop

    ; Step 1: prod[0..12] = x[0..7] * mu[0..4]
    lea rbx, [rel _sc_mu]
    xor r8d, r8d                ; i = 0..7
.mul_mu_i:
    mov r12, [rsi + r8*8]       ; x[i]
    xor r13d, r13d              ; carry = 0
    xor r9d, r9d                ; j = 0..4
.mul_mu_j:
    mov rax, r12
    mul qword [rbx + r9*8]      ; rdx:rax = x[i] * mu[j]
    lea r10, [r8 + r9]
    add rax, [rbp + r10*8]
    adc rdx, 0
    add rax, r13
    adc rdx, 0
    mov [rbp + r10*8], rax
    mov r13, rdx
    inc r9d
    cmp r9d, 5
    jl .mul_mu_j

    mov [rbp + r8*8 + 5*8], r13
    inc r8d
    cmp r8d, 8
    jl .mul_mu_i

    ; Step 2 & 3: q = prod[8..12], compute ql[0..3] = (q * l) mod 2^256
    lea rbx, [rel _sc_l]
    xor r8d, r8d                ; i = 0..3
.mul_l_i:
    mov r12, [rbp + 8*8 + r8*8] ; q[i]
    xor r13d, r13d              ; carry = 0
    xor r9d, r9d                ; j = 0 .. (3 - i)
    mov r11d, 4
    sub r11d, r8d
.mul_l_j:
    mov rax, r12
    mul qword [rbx + r9*8]      ; rdx:rax = q[i] * l[j]
    lea r10, [r8 + r9]
    add rax, [rbp + 104 + r10*8]
    adc rdx, 0
    add rax, r13
    adc rdx, 0
    mov [rbp + 104 + r10*8], rax
    mov r13, rdx
    inc r9d
    cmp r9d, r11d
    jl .mul_l_j

    inc r8d
    cmp r8d, 4
    jl .mul_l_i

    ; Step 4: r[0..3] = x_lo[0..3] - ql[0..3]
    mov rax, [rbp + 136]
    sub rax, [rbp + 104]
    mov rcx, [rbp + 144]
    sbb rcx, [rbp + 112]
    mov rdx, [rbp + 152]
    sbb rdx, [rbp + 120]
    mov r8,  [rbp + 160]
    sbb r8,  [rbp + 128]

    ; Step 5: t[0..3] = r[0..3] - l[0..3], branchless select
    mov r9,  rax
    sub r9,  [rbx + 0]
    mov r10, rcx
    sbb r10, [rbx + 8]
    mov r11, rdx
    sbb r11, [rbx + 16]
    mov r12, r8
    sbb r12, [rbx + 24]

    sbb r13, r13                ; r13 = -1 if r < l (borrow), 0 if r >= l

    xor rax, r9
    and rax, r13
    xor r9, rax

    xor rcx, r10
    and rcx, r13
    xor r10, rcx

    xor rdx, r11
    and rdx, r13
    xor r11, rdx

    xor r8, r12
    and r8, r13
    xor r12, r8

    mov rdi, [rbp + 168]
    mov [rdi + 0], r9
    mov [rdi + 8], r10
    mov [rdi + 16], r11
    mov [rdi + 24], r12

    ; Zeroize stack temporaries (21 qwords = 168 bytes)
    KEX_ZERO_STACK_QWORDS 0, 21
    lfence

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_SC_REDUCE
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; sc_muladd(rdi=s32, rsi=a32, rdx=b32, rcx=c32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes s = (a * b + c) mod l for 32-byte LE scalars.
; Inputs:    rdi = uint8_t s[32], rsi = const uint8_t a[32],
;            rdx = const uint8_t b[32], rcx = const uint8_t c[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_SC_MULADD (96 bytes)
;   [rbp +  0 .. 63] : tmp[8] (64B)
;   [rbp + 64]       : s32    (8B)
; ============================================================================
sc_muladd:
    test rdi, rdi
    jz .err
    test rsi, rsi
    jz .err
    test rdx, rdx
    jz .err
    test rcx, rcx
    jz .err

    FN_PROLOGUE KEX_FRAME_SC_MULADD
    mov [rbp + 64], rdi

    ; Initialize tmp[0..3] = c[0..3], tmp[4..7] = 0
    mov rax, [rcx + 0]
    mov [rbp + 0], rax
    mov rax, [rcx + 8]
    mov [rbp + 8], rax
    mov rax, [rcx + 16]
    mov [rbp + 16], rax
    mov rax, [rcx + 24]
    mov [rbp + 24], rax
    xor eax, eax
    mov [rbp + 32], rax
    mov [rbp + 40], rax
    mov [rbp + 48], rax
    mov [rbp + 56], rax

    ; tmp[0..7] += a[0..3] * b[0..3]
    mov rbx, rdx                ; rbx = b32
    xor r8d, r8d                ; i = 0..3
.ma_i:
    mov r12, [rsi + r8*8]       ; a[i]
    xor r13d, r13d              ; carry = 0
    xor r9d, r9d                ; j = 0..3
.ma_j:
    mov rax, r12
    mul qword [rbx + r9*8]      ; rdx:rax = a[i] * b[j]
    lea r10, [r8 + r9]
    add rax, [rbp + r10*8]
    adc rdx, 0
    add rax, r13
    adc rdx, 0
    mov [rbp + r10*8], rax
    mov r13, rdx
    inc r9d
    cmp r9d, 4
    jl .ma_j

    ; Propagate carry into tmp[i+4 .. 7]
    lea r10, [r8 + 4]
.ma_carry:
    test r13, r13
    jz .ma_next_i
    cmp r10, 8
    jge .ma_next_i
    add [rbp + r10*8], r13
    setc r13b
    movzx r13d, r13b
    inc r10
    jmp .ma_carry

.ma_next_i:
    inc r8d
    cmp r8d, 4
    jl .ma_i

    ; Reduce 64-byte tmp mod l into s32
    mov rdi, [rbp + 64]
    lea rsi, [rbp + 0]
    call sc_reduce

    ; Zeroize tmp[0..7] (8 qwords)
    KEX_ZERO_STACK_QWORDS 0, 8
    lfence

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_SC_MULADD
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; sc_is_canonical(rdi=s32) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Constant-time check whether 32-byte LE scalar s < l.
; Inputs:    rdi = const uint8_t s[32]
; Return:    rax = 1 if s < l (canonical), 0 if s >= l or s == NULL
; Clobbers:  rax, rcx, rdx, r8, r9
; Stack:     Leaf (0 bytes)
; ============================================================================
sc_is_canonical:
    test rdi, rdi
    jz .not_canon
    lea r9, [rel _sc_l]
    mov rax, [rdi + 0]
    sub rax, [r9 + 0]
    mov rcx, [rdi + 8]
    sbb rcx, [r9 + 8]
    mov rdx, [rdi + 16]
    sbb rdx, [r9 + 16]
    mov r8,  [rdi + 24]
    sbb r8,  [r9 + 24]
    sbb eax, eax                ; -1 if borrow (s < l), 0 if s >= l
    neg eax                     ; 1 if s < l, 0 if s >= l
    movzx rax, eax
    ret
.not_canon:
    xor eax, eax
    ret
