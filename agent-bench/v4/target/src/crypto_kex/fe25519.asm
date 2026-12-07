; ============================================================================
; src/crypto_kex/fe25519.asm — GF(2^255 - 19) Field Arithmetic (5x51-bit)
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Representation:
;   f = f0 + f1*2^51 + f2*2^102 + f3*2^153 + f4*2^204
;   Stored as 5 x 64-bit unsigned limbs (40 bytes).
;
; Constant-Time Guarantee:
;   All functions in this file are 100% constant-time: zero secret-dependent
;   branches and zero secret-dependent memory accesses.
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "crypto_kex.inc"

section .text
global fe_0
global fe_1
global fe_copy
global fe_cmov
global fe_cswap
global fe_add
global fe_sub
global fe_neg
global fe_carry
global fe_mul
global fe_sq
global fe_sq2
global fe_mul121666
global fe_reduce
global fe_frombytes
global fe_tobytes
global fe_iszero
global fe_isnegative
global fe_pow22523
global fe_invert

; ============================================================================
; fe_0(rdi=out)
; ----------------------------------------------------------------------------
; Purpose:   Sets field element `out` to 0.
; Inputs:    rdi = fe25519* out
; Return:    None (void)
; Clobbers:  rax
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_0:
    xor eax, eax
    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rax
    mov [rdi + fe25519.l2], rax
    mov [rdi + fe25519.l3], rax
    mov [rdi + fe25519.l4], rax
    ret

; ============================================================================
; fe_1(rdi=out)
; ----------------------------------------------------------------------------
; Purpose:   Sets field element `out` to 1.
; Inputs:    rdi = fe25519* out
; Return:    None (void)
; Clobbers:  rax
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_1:
    xor eax, eax
    mov qword [rdi + fe25519.l0], 1
    mov [rdi + fe25519.l1], rax
    mov [rdi + fe25519.l2], rax
    mov [rdi + fe25519.l3], rax
    mov [rdi + fe25519.l4], rax
    ret

; ============================================================================
; fe_copy(rdi=out, rsi=in)
; ----------------------------------------------------------------------------
; Purpose:   Copies 5x51-bit field element from `in` to `out`.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* in
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_copy:
    mov rax, [rsi + fe25519.l0]
    mov rcx, [rsi + fe25519.l1]
    mov rdx, [rsi + fe25519.l2]
    mov r8,  [rsi + fe25519.l3]
    mov r9,  [rsi + fe25519.l4]
    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], r8
    mov [rdi + fe25519.l4], r9
    ret

; ============================================================================
; fe_cmov(rdi=f, rsi=g, rdx=b)
; ----------------------------------------------------------------------------
; Purpose:   Constant-time conditional move: if (b & 1) f = g.
; Inputs:    rdi = fe25519* f, rsi = const fe25519* g, rdx = uint64_t b
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_cmov:
    and rdx, 1
    neg rdx                     ; rdx = 0 or 0xffffffffffffffff

%assign _i 0
%rep 5
    mov rax, [rdi + _i*8]
    mov rcx, [rsi + _i*8]
    mov r8, rcx
    xor r8, rax
    and r8, rdx
    xor rax, r8
    mov [rdi + _i*8], rax
%assign _i _i + 1
%endrep
    ret

; ============================================================================
; fe_cswap(rdi=f, rsi=g, rdx=b)
; ----------------------------------------------------------------------------
; Purpose:   Constant-time branchless conditional swap of `f` and `g`.
; Inputs:    rdi = fe25519* f, rsi = fe25519* g, rdx = uint64_t b
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_cswap:
    and rdx, 1
    neg rdx                     ; rdx = 0 or 0xffffffffffffffff

%assign _i 0
%rep 5
    mov rax, [rdi + _i*8]
    mov rcx, [rsi + _i*8]
    mov r8, rax
    xor r8, rcx
    and r8, rdx
    xor rax, r8
    xor rcx, r8
    mov [rdi + _i*8], rax
    mov [rsi + _i*8], rcx
%assign _i _i + 1
%endrep
    ret

; ============================================================================
; fe_carry(rdi=f)
; ----------------------------------------------------------------------------
; Purpose:   Propagates carries across all 5 limbs in-place so each limb
;            satisfies f_i < 2^51 + 2^14.
; Inputs:    rdi = fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_carry:
    mov rax, [rdi + fe25519.l0]
    mov rcx, [rdi + fe25519.l1]
    mov rdx, [rdi + fe25519.l2]
    mov r8,  [rdi + fe25519.l3]
    mov r9,  [rdi + fe25519.l4]
    mov r10, FE_MASK51

    ; Pass 1: l0 -> l1 -> l2 -> l3 -> l4 -> l0 -> l1
    mov r11, rax
    shr r11, 51
    and rax, r10
    add rcx, r11

    mov r11, rcx
    shr r11, 51
    and rcx, r10
    add rdx, r11

    mov r11, rdx
    shr r11, 51
    and rdx, r10
    add r8, r11

    mov r11, r8
    shr r11, 51
    and r8, r10
    add r9, r11

    mov r11, r9
    shr r11, 51
    and r9, r10
    imul r11, r11, 19
    add rax, r11

    mov r11, rax
    shr r11, 51
    and rax, r10
    add rcx, r11

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], r8
    mov [rdi + fe25519.l4], r9
    ret

; ============================================================================
; fe_add(rdi=out, rsi=f, rdx=g)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = f + g (mod p) in normalized 5x51 form.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f, rdx = const fe25519* g
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_add:
    mov rax, [rsi + fe25519.l0]
    add rax, [rdx + fe25519.l0]
    mov rcx, [rsi + fe25519.l1]
    add rcx, [rdx + fe25519.l1]
    mov r8,  [rsi + fe25519.l2]
    add r8,  [rdx + fe25519.l2]
    mov r9,  [rsi + fe25519.l3]
    add r9,  [rdx + fe25519.l3]
    mov r10, [rsi + fe25519.l4]
    add r10, [rdx + fe25519.l4]

    mov r11, FE_MASK51

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov rdx, rcx
    shr rdx, 51
    and rcx, r11
    add r8, rdx

    mov rdx, r8
    shr rdx, 51
    and r8, r11
    add r9, rdx

    mov rdx, r9
    shr rdx, 51
    and r9, r11
    add r10, rdx

    mov rdx, r10
    shr rdx, 51
    and r10, r11
    imul rdx, rdx, 19
    add rax, rdx

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], r8
    mov [rdi + fe25519.l3], r9
    mov [rdi + fe25519.l4], r10
    ret

; ============================================================================
; fe_sub(rdi=out, rsi=f, rdx=g)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = f - g (mod p) using 16*p bias and carry pass.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f, rdx = const fe25519* g
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_sub:
    mov r11, FE_BIAS16_P0
    mov rax, [rsi + fe25519.l0]
    add rax, r11
    sub rax, [rdx + fe25519.l0]

    mov r11, FE_BIAS16_PN
    mov rcx, [rsi + fe25519.l1]
    add rcx, r11
    sub rcx, [rdx + fe25519.l1]

    mov r8,  [rsi + fe25519.l2]
    add r8,  r11
    sub r8,  [rdx + fe25519.l2]

    mov r9,  [rsi + fe25519.l3]
    add r9,  r11
    sub r9,  [rdx + fe25519.l3]

    mov r10, [rsi + fe25519.l4]
    add r10, r11
    sub r10, [rdx + fe25519.l4]

    mov r11, FE_MASK51

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov rdx, rcx
    shr rdx, 51
    and rcx, r11
    add r8, rdx

    mov rdx, r8
    shr rdx, 51
    and r8, r11
    add r9, rdx

    mov rdx, r9
    shr rdx, 51
    and r9, r11
    add r10, rdx

    mov rdx, r10
    shr rdx, 51
    and r10, r11
    imul rdx, rdx, 19
    add rax, rdx

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], r8
    mov [rdi + fe25519.l3], r9
    mov [rdi + fe25519.l4], r10
    ret

; ============================================================================
; fe_neg(rdi=out, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = -f (mod p) using 16*p bias and carry pass.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_neg:
    mov rax, FE_BIAS16_P0
    sub rax, [rsi + fe25519.l0]

    mov r11, FE_BIAS16_PN
    mov rcx, r11
    sub rcx, [rsi + fe25519.l1]

    mov r8,  r11
    sub r8,  [rsi + fe25519.l2]

    mov r9,  r11
    sub r9,  [rsi + fe25519.l3]

    mov r10, r11
    sub r10, [rsi + fe25519.l4]

    mov r11, FE_MASK51

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov rdx, rcx
    shr rdx, 51
    and rcx, r11
    add r8, rdx

    mov rdx, r8
    shr rdx, 51
    and r8, r11
    add r9, rdx

    mov rdx, r9
    shr rdx, 51
    and r9, r11
    add r10, rdx

    mov rdx, r10
    shr rdx, 51
    and r10, r11
    imul rdx, rdx, 19
    add rax, rdx

    mov rdx, rax
    shr rdx, 51
    and rax, r11
    add rcx, rdx

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], r8
    mov [rdi + fe25519.l3], r9
    mov [rdi + fe25519.l4], r10
    ret

; ============================================================================
; fe_mul(rdi=out, rsi=f, rdx=g)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = f * g (mod p) using 5x51-bit schoolbook multiply
;            with 128-bit accumulators and two-pass carry propagation.
;            Aliasing (out == f or out == g) is fully supported.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f, rdx = const fe25519* g
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_MUL (64 bytes)
;   [rbp + 0]  : g1_19 (qword)
;   [rbp + 8]  : g2_19 (qword)
;   [rbp + 16] : g3_19 (qword)
;   [rbp + 24] : g4_19 (qword)
;   [rbp + 32] : out ptr (qword)
;   [rbp + 40] : g ptr (qword)
; ============================================================================
fe_mul:
    FN_PROLOGUE KEX_FRAME_FE_MUL
    mov [rbp + 32], rdi
    mov rdi, rdx                ; rdi = g
    mov [rbp + 40], rdi

    ; Precompute 19 * g1..g4
    mov rax, [rdi + fe25519.l1]
    imul rax, rax, 19
    mov [rbp + 0], rax
    mov rax, [rdi + fe25519.l2]
    imul rax, rax, 19
    mov [rbp + 8], rax
    mov rax, [rdi + fe25519.l3]
    imul rax, rax, 19
    mov [rbp + 16], rax
    mov rax, [rdi + fe25519.l4]
    imul rax, rax, 19
    mov [rbp + 24], rax

    ; Load f0..f4 into rbx, r12, r13, r14, r15 (preserved by FN_PROLOGUE)
    mov rbx, [rsi + fe25519.l0]
    mov r12, [rsi + fe25519.l1]
    mov r13, [rsi + fe25519.l2]
    mov r14, [rsi + fe25519.l3]
    mov r15, [rsi + fe25519.l4]

    ; --- Compute h0 = f0*g0 + f1*g4_19 + f2*g3_19 + f3*g2_19 + f4*g1_19 ---
    mov rax, rbx
    mul qword [rdi + fe25519.l0]
    mov r8, rax
    mov r9, rdx

    mov rax, r12
    mul qword [rbp + 24]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rbp + 8]
    add r8, rax
    adc r9, rdx

    mov rax, r15
    mul qword [rbp + 0]
    add r8, rax
    adc r9, rdx
    ; h0 = (r9:r8), carry0 = h0 >> 51
    mov r10, r8
    shrd r10, r9, 51
    mov r11, FE_MASK51
    and r8, r11
    push r8                     ; save l0 on stack temporarily (keep track of rsp!)

    ; --- Compute h1 = f0*g1 + f1*g0 + f2*g4_19 + f3*g3_19 + f4*g2_19 + c0 ---
    mov r8, r10                 ; start with c0
    xor r9, r9

    mov rax, rbx
    mul qword [rdi + fe25519.l1]
    add r8, rax
    adc r9, rdx

    mov rax, r12
    mul qword [rdi + fe25519.l0]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rbp + 24]
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    mov rax, r15
    mul qword [rbp + 8]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; save l1

    ; --- Compute h2 = f0*g2 + f1*g1 + f2*g0 + f3*g4_19 + f4*g3_19 + c1 ---
    mov r8, r10
    xor r9, r9

    mov rax, rbx
    mul qword [rdi + fe25519.l2]
    add r8, rax
    adc r9, rdx

    mov rax, r12
    mul qword [rdi + fe25519.l1]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rdi + fe25519.l0]
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rbp + 24]
    add r8, rax
    adc r9, rdx

    mov rax, r15
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; save l2

    ; --- Compute h3 = f0*g3 + f1*g2 + f2*g1 + f3*g0 + f4*g4_19 + c2 ---
    mov r8, r10
    xor r9, r9

    mov rax, rbx
    mul qword [rdi + fe25519.l3]
    add r8, rax
    adc r9, rdx

    mov rax, r12
    mul qword [rdi + fe25519.l2]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rdi + fe25519.l1]
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rdi + fe25519.l0]
    add r8, rax
    adc r9, rdx

    mov rax, r15
    mul qword [rbp + 24]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; save l3

    ; --- Compute h4 = f0*g4 + f1*g3 + f2*g2 + f3*g1 + f4*g0 + c3 ---
    mov r8, r10
    xor r9, r9

    mov rax, rbx
    mul qword [rdi + fe25519.l4]
    add r8, rax
    adc r9, rdx

    mov rax, r12
    mul qword [rdi + fe25519.l3]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rdi + fe25519.l2]
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rdi + fe25519.l1]
    add r8, rax
    adc r9, rdx

    mov rax, r15
    mul qword [rdi + fe25519.l0]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11                 ; r8 = l4

    ; Pop l3, l2, l1, l0
    pop rcx                     ; l3
    pop rdx                     ; l2
    pop r9                      ; l1
    pop rax                     ; l0

    ; Wrap carry c4 = r10 * 19 -> l0 -> l1
    imul r10, r10, 19
    add rax, r10
    mov r10, rax
    shr r10, 51
    and rax, r11
    add r9, r10

    mov rdi, [rbp + 32]
    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], r9
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], rcx
    mov [rdi + fe25519.l4], r8

    FN_EPILOGUE KEX_FRAME_FE_MUL

; ============================================================================
; fe_sq(rdi=out, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = f^2 (mod p) using symmetric 5x51-bit squaring.
;            Aliasing (out == f) is fully supported.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_MUL (64 bytes)
; ============================================================================
fe_sq:
    FN_PROLOGUE KEX_FRAME_FE_MUL
    mov [rbp + 32], rdi

    mov rbx, [rsi + fe25519.l0]
    mov r12, [rsi + fe25519.l1]
    mov r13, [rsi + fe25519.l2]
    mov r14, [rsi + fe25519.l3]
    mov r15, [rsi + fe25519.l4]

    ; Precompute doubled/19x/38x factors
    lea rax, [rbx + rbx]
    mov [rbp + 0], rax          ; 2*f0
    lea rax, [r12 + r12]
    mov [rbp + 8], rax          ; 2*f1
    imul rax, r15, 38
    mov [rbp + 16], rax         ; 38*f4
    imul rax, r14, 38
    mov [rbp + 24], rax         ; 38*f3

    mov r11, FE_MASK51

    ; --- h0 = f0^2 + f1*(38*f4) + f2*(38*f3) ---
    mov rax, rbx
    mul rbx
    mov r8, rax
    mov r9, rdx

    mov rax, r12
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rbp + 24]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; l0

    ; --- h1 = (2*f0)*f1 + f2*(38*f4) + 19*f3^2 + c0 ---
    mov r8, r10
    xor r9, r9

    mov rax, [rbp + 0]
    mul r12
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    imul rcx, r14, 19
    mov rax, r14
    mul rcx
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; l1

    ; --- h2 = (2*f0)*f2 + f1^2 + f3*(38*f4) + c1 ---
    mov r8, r10
    xor r9, r9

    mov rax, [rbp + 0]
    mul r13
    add r8, rax
    adc r9, rdx

    mov rax, r12
    mul r12
    add r8, rax
    adc r9, rdx

    mov rax, r14
    mul qword [rbp + 16]
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; l2

    ; --- h3 = (2*f0)*f3 + (2*f1)*f2 + 19*f4^2 + c2 ---
    mov r8, r10
    xor r9, r9

    mov rax, [rbp + 0]
    mul r14
    add r8, rax
    adc r9, rdx

    mov rax, [rbp + 8]
    mul r13
    add r8, rax
    adc r9, rdx

    imul rcx, r15, 19
    mov rax, r15
    mul rcx
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11
    push r8                     ; l3

    ; --- h4 = (2*f0)*f4 + (2*f1)*f3 + f2^2 + c3 ---
    mov r8, r10
    xor r9, r9

    mov rax, [rbp + 0]
    mul r15
    add r8, rax
    adc r9, rdx

    mov rax, [rbp + 8]
    mul r14
    add r8, rax
    adc r9, rdx

    mov rax, r13
    mul r13
    add r8, rax
    adc r9, rdx

    mov r10, r8
    shrd r10, r9, 51
    and r8, r11                 ; l4

    pop rcx                     ; l3
    pop rdx                     ; l2
    pop r9                      ; l1
    pop rax                     ; l0

    imul r10, r10, 19
    add rax, r10
    mov r10, rax
    shr r10, 51
    and rax, r11
    add r9, r10

    mov rdi, [rbp + 32]
    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], r9
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], rcx
    mov [rdi + fe25519.l4], r8

    FN_EPILOGUE KEX_FRAME_FE_MUL

; ============================================================================
; fe_sq2(rdi=out, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = 2 * f^2 (mod p).
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
fe_sq2:
    FN_PROLOGUE 0
    mov rbx, rdi
    call fe_sq
    mov rdi, rbx
    mov rsi, rbx
    mov rdx, rbx
    call fe_add
    FN_EPILOGUE 0

; ============================================================================
; fe_mul121666(rdi=out, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = 121666 * f (mod p) for X25519 ladder step.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_mul121666:
    mov r10, X25519_A24_PLUS
    mov r11, FE_MASK51

    mov rax, [rsi + fe25519.l0]
    mul r10
    mov r8, rax
    shrd r8, rdx, 51
    and rax, r11
    push rax                    ; l0

    mov rax, [rsi + fe25519.l1]
    mul r10
    add rax, r8
    adc rdx, 0
    mov r8, rax
    shrd r8, rdx, 51
    and rax, r11
    push rax                    ; l1

    mov rax, [rsi + fe25519.l2]
    mul r10
    add rax, r8
    adc rdx, 0
    mov r8, rax
    shrd r8, rdx, 51
    and rax, r11
    push rax                    ; l2

    mov rax, [rsi + fe25519.l3]
    mul r10
    add rax, r8
    adc rdx, 0
    mov r8, rax
    shrd r8, rdx, 51
    and rax, r11
    push rax                    ; l3

    mov rax, [rsi + fe25519.l4]
    mul r10
    add rax, r8
    adc rdx, 0
    mov r8, rax
    shrd r8, rdx, 51
    and rax, r11
    mov r9, rax                 ; l4

    pop rcx                     ; l3
    pop rdx                     ; l2
    pop r10                     ; l1
    pop rax                     ; l0

    imul r8, r8, 19
    add rax, r8
    mov r8, rax
    shr r8, 51
    and rax, r11
    add r10, r8

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], r10
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], rcx
    mov [rdi + fe25519.l4], r9
    ret

; ============================================================================
; fe_reduce(rdi=out, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Full canonical reduction of `f` modulo p = 2^255 - 19 so that
;            each limb is in [0, 2^51 - 1] and the value is in [0, p - 1].
; Inputs:    rdi = fe25519* out, rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
fe_reduce:
    FN_PROLOGUE 0
    mov rax, [rsi + fe25519.l0]
    mov rcx, [rsi + fe25519.l1]
    mov rdx, [rsi + fe25519.l2]
    mov r8,  [rsi + fe25519.l3]
    mov r9,  [rsi + fe25519.l4]
    mov r10, FE_MASK51

    ; Two full carry passes so 0 <= h < 2^255
%rep 2
    mov r11, rax
    shr r11, 51
    and rax, r10
    add rcx, r11

    mov r11, rcx
    shr r11, 51
    and rcx, r10
    add rdx, r11

    mov r11, rdx
    shr r11, 51
    and rdx, r10
    add r8, r11

    mov r11, r8
    shr r11, 51
    and r8, r10
    add r9, r11

    mov r11, r9
    shr r11, 51
    and r9, r10
    imul r11, r11, 19
    add rax, r11
%endrep

    ; Compute t = h + 19, tracking carry q out of bit 255
    lea rbx, [rax + 19]
    mov r11, rbx
    shr r11, 51
    and rbx, r10                ; t0

    lea r12, [rcx + r11]
    mov r11, r12
    shr r11, 51
    and r12, r10                ; t1

    lea r13, [rdx + r11]
    mov r11, r13
    shr r11, 51
    and r13, r10                ; t2

    lea r14, [r8 + r11]
    mov r11, r14
    shr r11, 51
    and r14, r10                ; t3

    lea r15, [r9 + r11]
    mov r11, r15
    shr r11, 51                 ; q in {0, 1}
    and r15, r10                ; t4

    ; Branchless mask: m = -q (0 if h < p, -1 if h >= p)
    neg r11

    xor rbx, rax
    and rbx, r11
    xor rax, rbx

    xor r12, rcx
    and r12, r11
    xor rcx, r12

    xor r13, rdx
    and r13, r11
    xor rdx, r13

    xor r14, r8
    and r14, r11
    xor r8, r14

    xor r15, r9
    and r15, r11
    xor r9, r15

    mov [rdi + fe25519.l0], rax
    mov [rdi + fe25519.l1], rcx
    mov [rdi + fe25519.l2], rdx
    mov [rdi + fe25519.l3], r8
    mov [rdi + fe25519.l4], r9
    FN_EPILOGUE 0

; ============================================================================
; fe_frombytes(rdi=out, rsi=in32)
; ----------------------------------------------------------------------------
; Purpose:   Decodes 32-byte little-endian integer into 5x51-bit limbs,
;            clearing bit 255 per RFC 7748 §5.
; Inputs:    rdi = fe25519* out, rsi = const uint8_t in[32]
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Leaf (0 bytes)
; ============================================================================
fe_frombytes:
    mov rax, [rsi + 0]          ; w0
    mov rcx, [rsi + 8]          ; w1
    mov rdx, [rsi + 16]         ; w2
    mov r8,  [rsi + 24]         ; w3
    btr r8, 63                  ; clear bit 255
    mov r11, FE_MASK51

    ; l0 = w0 & MASK51
    mov r9, rax
    and r9, r11
    mov [rdi + fe25519.l0], r9

    ; l1 = ((w0 >> 51) | (w1 << 13)) & MASK51
    shr rax, 51
    mov r9, rcx
    shl r9, 13
    or rax, r9
    and rax, r11
    mov [rdi + fe25519.l1], rax

    ; l2 = ((w1 >> 38) | (w2 << 26)) & MASK51
    shr rcx, 38
    mov r9, rdx
    shl r9, 26
    or rcx, r9
    and rcx, r11
    mov [rdi + fe25519.l2], rcx

    ; l3 = ((w2 >> 25) | (w3 << 39)) & MASK51
    shr rdx, 25
    mov r9, r8
    shl r9, 39
    or rdx, r9
    and rdx, r11
    mov [rdi + fe25519.l3], rdx

    ; l4 = (w3 >> 12) & MASK51
    shr r8, 12
    and r8, r11
    mov [rdi + fe25519.l4], r8
    ret

; ============================================================================
; fe_tobytes(rdi=out32, rsi=f)
; ----------------------------------------------------------------------------
; Purpose:   Canonically reduces `f` mod p and encodes as 32-byte little-endian.
; Inputs:    rdi = uint8_t out[32], rsi = const fe25519* f
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_TOBYTES (48 bytes)
; ============================================================================
fe_tobytes:
    FN_PROLOGUE KEX_FRAME_FE_TOBYTES
    mov rbx, rdi                ; save out32
    lea rdi, [rbp + 0]
    call fe_reduce

    mov rax, [rbp + fe25519.l0]
    mov rcx, [rbp + fe25519.l1]
    mov rdx, [rbp + fe25519.l2]
    mov r8,  [rbp + fe25519.l3]
    mov r9,  [rbp + fe25519.l4]

    ; w0 = l0 | (l1 << 51)
    mov r10, rcx
    shl r10, 51
    or rax, r10
    mov [rbx + 0], rax

    ; w1 = (l1 >> 13) | (l2 << 38)
    shr rcx, 13
    mov r10, rdx
    shl r10, 38
    or rcx, r10
    mov [rbx + 8], rcx

    ; w2 = (l2 >> 26) | (l3 << 25)
    shr rdx, 26
    mov r10, r8
    shl r10, 25
    or rdx, r10
    mov [rbx + 16], rdx

    ; w3 = (l3 >> 39) | (l4 << 12)
    shr r8, 39
    mov r10, r9
    shl r10, 12
    or r8, r10
    mov [rbx + 24], r8

    FN_EPILOGUE KEX_FRAME_FE_TOBYTES

; ============================================================================
; fe_iszero(rdi=f) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Constant-time check whether f == 0 (mod p).
; Inputs:    rdi = const fe25519* f
; Return:    rax = 1 if f == 0 (mod p), 0 otherwise
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_TOBYTES (48 bytes)
; ============================================================================
fe_iszero:
    FN_PROLOGUE KEX_FRAME_FE_TOBYTES
    mov rsi, rdi
    lea rdi, [rbp + 0]
    call fe_reduce

    mov rax, [rbp + fe25519.l0]
    or rax,  [rbp + fe25519.l1]
    or rax,  [rbp + fe25519.l2]
    or rax,  [rbp + fe25519.l3]
    or rax,  [rbp + fe25519.l4]
    test rax, rax
    setz al
    movzx rax, al
    FN_EPILOGUE KEX_FRAME_FE_TOBYTES

; ============================================================================
; fe_isnegative(rdi=f) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Returns least-significant bit of canonical encoding of `f`.
; Inputs:    rdi = const fe25519* f
; Return:    rax = 1 if odd (negative), 0 if even
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_TOBYTES (48 bytes)
; ============================================================================
fe_isnegative:
    FN_PROLOGUE KEX_FRAME_FE_TOBYTES
    mov rsi, rdi
    lea rdi, [rbp + 0]
    call fe_tobytes
    movzx eax, byte [rbp + 0]
    and eax, 1
    FN_EPILOGUE KEX_FRAME_FE_TOBYTES

; ============================================================================
; Helper macro: _fe_sq_n dst, src, count (clobbers rdi, rsi, rcx, ...)
; ============================================================================
%macro _FE_SQ_N 3
    mov rdi, %1
    mov rsi, %2
    call fe_sq
%if %3 > 1
    mov r12d, %3 - 1
%%sq_loop:
    mov rdi, %1
    mov rsi, %1
    call fe_sq
    dec r12d
    jnz %%sq_loop
%endif
%endmacro

; ============================================================================
; fe_pow22523(rdi=out, rsi=z)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = z^((p - 5) / 8) = z^(2^252 - 3) mod p.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* z
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_INVERT (320 bytes)
;   [rbp + 0]   : t0 (40B)
;   [rbp + 48]  : t1 (40B)
;   [rbp + 96]  : t2 (40B)
;   [rbp + 144] : out ptr (8B)
;   [rbp + 152] : z ptr (8B)
; ============================================================================
fe_pow22523:
    FN_PROLOGUE KEX_FRAME_FE_INVERT
    mov [rbp + 144], rdi
    mov [rbp + 152], rsi
    lea rbx, [rbp + 0]          ; t0
    lea r13, [rbp + 48]         ; t1
    lea r14, [rbp + 96]         ; t2

    ; t0 = z^2
    mov rdi, rbx
    call fe_sq
    ; t1 = t0^4 = z^8
    _FE_SQ_N r13, rbx, 2
    ; t1 = z^9
    mov rdi, r13
    mov rsi, r13
    mov rdx, [rbp + 152]
    call fe_mul
    ; t0 = z^11
    mov rdi, rbx
    mov rsi, rbx
    mov rdx, r13
    call fe_mul
    ; t0 = z^22
    mov rdi, rbx
    mov rsi, rbx
    call fe_sq
    ; t0 = z^(2^5 - 1)
    mov rdi, rbx
    mov rsi, rbx
    mov rdx, r13
    call fe_mul

    ; t1 = z^(2^10 - 2^5)
    _FE_SQ_N r13, rbx, 5
    ; t0 = z^(2^10 - 1)
    mov rdi, rbx
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    ; t1 = z^(2^20 - 2^10)
    _FE_SQ_N r13, rbx, 10
    ; t1 = z^(2^20 - 1)
    mov rdi, r13
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    ; t2 = z^(2^40 - 2^20)
    _FE_SQ_N r14, r13, 20
    ; t1 = z^(2^40 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t1 = z^(2^50 - 2^10)
    _FE_SQ_N r13, r13, 10
    ; t0 = z^(2^50 - 1)
    mov rdi, rbx
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    ; t1 = z^(2^100 - 2^50)
    _FE_SQ_N r13, rbx, 50
    ; t1 = z^(2^100 - 1)
    mov rdi, r13
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    ; t2 = z^(2^200 - 2^100)
    _FE_SQ_N r14, r13, 100
    ; t1 = z^(2^200 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t1 = z^(2^250 - 2^50)
    _FE_SQ_N r13, r13, 50
    ; t0 = z^(2^250 - 1)
    mov rdi, rbx
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    ; t0 = z^(2^252 - 4)
    _FE_SQ_N rbx, rbx, 2
    ; out = z^(2^252 - 3)
    mov rdi, [rbp + 144]
    mov rsi, rbx
    mov rdx, [rbp + 152]
    call fe_mul

    FN_EPILOGUE KEX_FRAME_FE_INVERT

; ============================================================================
; fe_invert(rdi=out, rsi=z)
; ----------------------------------------------------------------------------
; Purpose:   Computes out = z^(p - 2) = z^(2^255 - 21) mod p via addition
;            chain (254 squarings, 11 multiplications). Returns 0 for z = 0.
; Inputs:    rdi = fe25519* out, rsi = const fe25519* z
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_FE_INVERT (320 bytes)
;   [rbp + 0]   : t0 (40B)
;   [rbp + 48]  : t1 (40B)
;   [rbp + 96]  : t2 (40B)
;   [rbp + 144] : t3 (40B)
;   [rbp + 192] : out ptr (8B)
;   [rbp + 200] : z ptr (8B)
; ============================================================================
fe_invert:
    FN_PROLOGUE KEX_FRAME_FE_INVERT
    mov [rbp + 192], rdi
    mov [rbp + 200], rsi
    lea rbx, [rbp + 0]          ; t0
    lea r13, [rbp + 48]         ; t1
    lea r14, [rbp + 96]         ; t2
    lea r15, [rbp + 144]        ; t3

    ; t0 = z^2
    mov rdi, rbx
    call fe_sq
    ; t1 = t0^4 = z^8
    _FE_SQ_N r13, rbx, 2
    ; t1 = z^9
    mov rdi, r13
    mov rsi, r13
    mov rdx, [rbp + 200]
    call fe_mul
    ; t0 = z^11
    mov rdi, rbx
    mov rsi, rbx
    mov rdx, r13
    call fe_mul
    ; t2 = z^22
    mov rdi, r14
    mov rsi, rbx
    call fe_sq
    ; t1 = z^(2^5 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t2 = z^(2^10 - 2^5)
    _FE_SQ_N r14, r13, 5
    ; t1 = z^(2^10 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t2 = z^(2^20 - 2^10)
    _FE_SQ_N r14, r13, 10
    ; t2 = z^(2^20 - 1)
    mov rdi, r14
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t3 = z^(2^40 - 2^20)
    _FE_SQ_N r15, r14, 20
    ; t2 = z^(2^40 - 1)
    mov rdi, r14
    mov rsi, r15
    mov rdx, r14
    call fe_mul

    ; t2 = z^(2^50 - 2^10)
    _FE_SQ_N r14, r14, 10
    ; t1 = z^(2^50 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t2 = z^(2^100 - 2^50)
    _FE_SQ_N r14, r13, 50
    ; t2 = z^(2^100 - 1)
    mov rdi, r14
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t3 = z^(2^200 - 2^100)
    _FE_SQ_N r15, r14, 100
    ; t2 = z^(2^200 - 1)
    mov rdi, r14
    mov rsi, r15
    mov rdx, r14
    call fe_mul

    ; t2 = z^(2^250 - 2^50)
    _FE_SQ_N r14, r14, 50
    ; t1 = z^(2^250 - 1)
    mov rdi, r13
    mov rsi, r14
    mov rdx, r13
    call fe_mul

    ; t1 = z^(2^255 - 2^5)
    _FE_SQ_N r13, r13, 5
    ; out = z^(2^255 - 21) = z^(p - 2)
    mov rdi, [rbp + 192]
    mov rsi, r13
    mov rdx, rbx
    call fe_mul

    FN_EPILOGUE KEX_FRAME_FE_INVERT
