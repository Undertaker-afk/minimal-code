; ============================================================================
; src/crypto_kex/x25519.asm — RFC 7748 X25519 Key Exchange (Montgomery Ladder)
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Constant-Time Guarantee:
;   - 255-step Montgomery ladder with branchless fe_cswap
;   - Zero secret-dependent branches or memory accesses
;   - Stack frame (clamped scalar & intermediates) zeroized before return
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "crypto_kex.inc"

extern fe_0
extern fe_1
extern fe_copy
extern fe_cswap
extern fe_add
extern fe_sub
extern fe_mul
extern fe_sq
extern fe_mul121666
extern fe_frombytes
extern fe_tobytes
extern fe_invert

section .rodata
    align 16
_x25519_basepoint_u:
    db 9, 0, 0, 0, 0, 0, 0, 0
    db 0, 0, 0, 0, 0, 0, 0, 0
    db 0, 0, 0, 0, 0, 0, 0, 0
    db 0, 0, 0, 0, 0, 0, 0, 0

section .text
global x25519_clamp_scalar
global x25519_scalarmult
global x25519_keygen
global x25519_is_low_order
global x25519_scalarmult_checked

; ============================================================================
; x25519_clamp_scalar(rdi=out32, rsi=in32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Copies 32-byte scalar and applies RFC 7748 §5 clamping:
;            out[0] &= 248, out[31] &= 127, out[31] |= 64.
; Inputs:    rdi = uint8_t out[32], rsi = const uint8_t in[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx
; Stack:     Leaf (0 bytes)
; ============================================================================
x25519_clamp_scalar:
    test rdi, rdi
    jz .err_inval
    test rsi, rsi
    jz .err_inval

    mov rax, [rsi + 0]
    mov rcx, [rsi + 8]
    mov rdx, [rsi + 16]
    mov r8,  [rsi + 24]
    mov [rdi + 0], rax
    mov [rdi + 8], rcx
    mov [rdi + 16], rdx
    mov [rdi + 24], r8

    and byte [rdi + 0], 0xf8
    and byte [rdi + 31], 0x7f
    or  byte [rdi + 31], 0x40
    xor eax, eax
    ret

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; x25519_scalarmult(rdi=out32, rsi=scalar32, rdx=u32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Computes X25519(scalar, u) per RFC 7748 §5 using a constant-time
;            255-step Montgomery ladder.
; Inputs:    rdi = uint8_t out[32]
;            rsi = const uint8_t scalar[32]
;            rdx = const uint8_t u[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_X25519 (448 bytes)
;   [rbp +   0] : e[32]   (clamped scalar)
;   [rbp +  32] : x1      (40B)
;   [rbp +  72] : x2      (40B)
;   [rbp + 112] : z2      (40B)
;   [rbp + 152] : x3      (40B)
;   [rbp + 192] : z3      (40B)
;   [rbp + 232] : t0      (40B)
;   [rbp + 272] : t1      (40B)
;   [rbp + 312] : t2      (40B)
;   [rbp + 352] : t3      (40B)
;   [rbp + 392] : out32   (8B)
; ============================================================================
x25519_scalarmult:
    test rdi, rdi
    jz .early_inval
    test rsi, rsi
    jz .early_inval
    test rdx, rdx
    jz .early_inval

    FN_PROLOGUE KEX_FRAME_X25519
    mov [rbp + 392], rdi        ; save out32
    mov rbx, rdx                ; rbx = u32

    ; Clamp scalar into [rbp + 0]
    lea rdi, [rbp + 0]
    call x25519_clamp_scalar

    ; x1 = fe_frombytes(u32)
    lea rdi, [rbp + 32]
    mov rsi, rbx
    call fe_frombytes

    ; x2 = 1, z2 = 0, x3 = x1, z3 = 1
    lea rdi, [rbp + 72]
    call fe_1
    lea rdi, [rbp + 112]
    call fe_0
    lea rdi, [rbp + 152]
    lea rsi, [rbp + 32]
    call fe_copy
    lea rdi, [rbp + 192]
    call fe_1

    xor r12d, r12d              ; swap = 0
    mov r13d, 254               ; pos = 254 down to 0

.ladder_loop:
    ; kt = (e[pos >> 3] >> (pos & 7)) & 1
    mov eax, r13d
    shr eax, 3
    movzx eax, byte [rbp + rax]
    mov ecx, r13d
    and ecx, 7
    shr eax, cl
    and eax, 1
    mov r14d, eax               ; save kt in r14d

    ; swap ^= kt
    xor r12d, r14d

    ; fe_cswap(x2, x3, swap); fe_cswap(z2, z3, swap)
    lea rdi, [rbp + 72]
    lea rsi, [rbp + 152]
    mov rdx, r12
    call fe_cswap

    lea rdi, [rbp + 112]
    lea rsi, [rbp + 192]
    mov rdx, r12
    call fe_cswap

    mov r12d, r14d              ; swap = kt

    ; t0 = A = x2 + z2
    lea rdi, [rbp + 232]
    lea rsi, [rbp + 72]
    lea rdx, [rbp + 112]
    call fe_add

    ; x2 = B = x2 - z2
    lea rdi, [rbp + 72]
    lea rsi, [rbp + 72]
    lea rdx, [rbp + 112]
    call fe_sub

    ; z2 = C = x3 + z3
    lea rdi, [rbp + 112]
    lea rsi, [rbp + 152]
    lea rdx, [rbp + 192]
    call fe_add

    ; x3 = D = x3 - z3
    lea rdi, [rbp + 152]
    lea rsi, [rbp + 152]
    lea rdx, [rbp + 192]
    call fe_sub

    ; t1 = AA = A^2
    lea rdi, [rbp + 272]
    lea rsi, [rbp + 232]
    call fe_sq

    ; t2 = BB = B^2
    lea rdi, [rbp + 312]
    lea rsi, [rbp + 72]
    call fe_sq

    ; x3 = DA = D * A
    lea rdi, [rbp + 152]
    lea rsi, [rbp + 152]
    lea rdx, [rbp + 232]
    call fe_mul

    ; z2 = CB = C * B
    lea rdi, [rbp + 112]
    lea rsi, [rbp + 112]
    lea rdx, [rbp + 72]
    call fe_mul

    ; t0 = E = AA - BB
    lea rdi, [rbp + 232]
    lea rsi, [rbp + 272]
    lea rdx, [rbp + 312]
    call fe_sub

    ; x2 = AA * BB
    lea rdi, [rbp + 72]
    lea rsi, [rbp + 272]
    lea rdx, [rbp + 312]
    call fe_mul

    ; t3 = 121666 * E
    lea rdi, [rbp + 352]
    lea rsi, [rbp + 232]
    call fe_mul121666

    ; t3 = BB + 121666 * E (= AA + 121665 * E)
    lea rdi, [rbp + 352]
    lea rsi, [rbp + 352]
    lea rdx, [rbp + 312]
    call fe_add

    ; z2_new = E * (BB + 121666 * E) -> store in t1 temporarily, wait: we still need z2(CB) and x3(DA)!
    ; First compute z3 = x1 * (DA - CB)^2 and x3 = (DA + CB)^2 using x3(DA) and z2(CB)
    ; t1 = DA + CB
    lea rdi, [rbp + 272]
    lea rsi, [rbp + 152]
    lea rdx, [rbp + 112]
    call fe_add

    ; t2 = DA - CB
    lea rdi, [rbp + 312]
    lea rsi, [rbp + 152]
    lea rdx, [rbp + 112]
    call fe_sub

    ; x3 = (DA + CB)^2
    lea rdi, [rbp + 152]
    lea rsi, [rbp + 272]
    call fe_sq

    ; t2 = (DA - CB)^2
    lea rdi, [rbp + 312]
    lea rsi, [rbp + 312]
    call fe_sq

    ; z3 = x1 * (DA - CB)^2
    lea rdi, [rbp + 192]
    lea rsi, [rbp + 32]
    lea rdx, [rbp + 312]
    call fe_mul

    ; z2 = E * (BB + 121666 * E)
    lea rdi, [rbp + 112]
    lea rsi, [rbp + 232]
    lea rdx, [rbp + 352]
    call fe_mul

    dec r13d
    jns .ladder_loop

    ; Final conditional swap
    lea rdi, [rbp + 72]
    lea rsi, [rbp + 152]
    mov rdx, r12
    call fe_cswap

    lea rdi, [rbp + 112]
    lea rsi, [rbp + 192]
    mov rdx, r12
    call fe_cswap

    ; x2 = x2 * z2^(p-2)
    lea rdi, [rbp + 112]
    lea rsi, [rbp + 112]
    call fe_invert

    lea rdi, [rbp + 72]
    lea rsi, [rbp + 72]
    lea rdx, [rbp + 112]
    call fe_mul

    ; Encode output
    mov rdi, [rbp + 392]
    lea rsi, [rbp + 72]
    call fe_tobytes

    ; Zeroize secret stack state (400 bytes = 50 qwords)
    KEX_ZERO_STACK_QWORDS 0, 50
    lfence

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_X25519

.early_inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; x25519_keygen(rdi=pub32, rsi=priv32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Derives X25519 public key from 32-byte private scalar using
;            basepoint u = 9.
; Inputs:    rdi = uint8_t pub[32], rsi = const uint8_t priv[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     Tail-call to x25519_scalarmult
; ============================================================================
x25519_keygen:
    lea rdx, [rel _x25519_basepoint_u]
    jmp x25519_scalarmult

; ============================================================================
; x25519_is_low_order(rdi=shared32) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Constant-time check for all-zero X25519 output (RFC 7748 §6.1
;            contributory behaviour check).
; Inputs:    rdi = const uint8_t shared[32]
; Return:    rax = 1 if all-zero (low-order / invalid), 0 if non-zero
; Clobbers:  rax, rcx
; Stack:     Leaf (0 bytes)
; ============================================================================
x25519_is_low_order:
    test rdi, rdi
    jz .is_zero
    mov rax, [rdi + 0]
    or rax,  [rdi + 8]
    or rax,  [rdi + 16]
    or rax,  [rdi + 24]
    test rax, rax
    setz al
    movzx rax, al
    ret
.is_zero:
    mov rax, 1
    ret

; ============================================================================
; x25519_scalarmult_checked(rdi=out32, rsi=scalar32, rdx=u32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Performs X25519 scalar multiplication and rejects all-zero
;            non-contributory shared secrets per RFC 7748 §6.1.
; Inputs:    rdi = uint8_t out[32], rsi = const uint8_t scalar[32], rdx = const uint8_t u[32]
; Return:    rax = AEGIS_OK (0), AEGIS_ERR_INVAL (-1), or AEGIS_ERR_AUTH (-13)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
x25519_scalarmult_checked:
    FN_PROLOGUE 0
    mov rbx, rdi
    call x25519_scalarmult
    test rax, rax
    js .done
    mov rdi, rbx
    call x25519_is_low_order
    test rax, rax
    jz .ok
    mov rax, AEGIS_ERR_AUTH
    jmp .done
.ok:
    xor eax, eax
.done:
    FN_EPILOGUE 0
