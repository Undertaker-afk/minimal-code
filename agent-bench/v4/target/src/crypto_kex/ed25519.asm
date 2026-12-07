; ============================================================================
; src/crypto_kex/ed25519.asm — Extended Twisted Edwards & Ed25519 (RFC 8032)
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Curve Parameters:
;   -x^2 + y^2 = 1 + d*x^2*y^2 (mod p = 2^255 - 19)
;   Extended coordinates (X : Y : Z : T) where x = X/Z, y = Y/Z, x*y = T/Z.
; ============================================================================
default rel

%include "abi.inc"
%include "errors.inc"
%include "crypto_kex.inc"

extern aegis_consttime_eq
extern aegis_zeroize
extern fe_0
extern fe_1
extern fe_copy
extern fe_cmov
extern fe_add
extern fe_sub
extern fe_neg
extern fe_mul
extern fe_sq
extern fe_sq2
extern fe_frombytes
extern fe_tobytes
extern fe_iszero
extern fe_isnegative
extern fe_pow22523
extern fe_invert
extern kex_sha512_init
extern kex_sha512_update
extern kex_sha512_final
extern kex_sha512_hash
extern kex_sha512_zeroize
extern sc_reduce
extern sc_muladd
extern sc_is_canonical

section .rodata
    align 16
_fe_d:
    dq 0x00034dca135978a3, 0x0001a8283b156ebd, 0x0005e7a26001c029
    dq 0x000739c663a03cbb, 0x00052036cee2b6ff

    align 16
_fe_d2:
    dq 0x00069b9426b2f159, 0x00035050762add7a, 0x0003cf44c0038052
    dq 0x0006738cc7407977, 0x0002406d9dc56dff

    align 16
_fe_sqrtm1:
    dq 0x00061b274a0ea0b0, 0x0000d5a5fc8f189d, 0x0007ef5e9cbd0c60
    dq 0x00078595a6804c9e, 0x0002b8324804fc1d

    align 16
_ge_base_p3:
    ; X
    dq 0x00062d608f25d51a, 0x000412a4b4f6592a, 0x00075b7171a4b31d
    dq 0x0001ff60527118fe, 0x000216936d3cd6e5
    ; Y
    dq 0x0006666666666658, 0x0004cccccccccccc, 0x0001999999999999
    dq 0x0003333333333333, 0x0006666666666666
    ; Z = 1
    dq 1, 0, 0, 0, 0
    ; T = X * Y mod p
    dq 0x00068ab3a5b7dda3, 0x0000eea2a5eadbb, 0x0002af8df483c27e
    dq 0x000332b375274732, 0x00067875f0fd78b7

section .text
global ge_p3_0
global ge_p2_0
global ge_p3_to_p2
global ge_p3_to_cached
global ge_p1p1_to_p2
global ge_p1p1_to_p3
global ge_p2_dbl
global ge_p3_dbl
global ge_add
global ge_sub
global ge_p3_tobytes
global ge_tobytes
global ge_frombytes_negate_vartime
global ge_scalarmult_base
global ge_double_scalarmult_vartime
global ed25519_keygen
global ed25519_sign
global ed25519_verify

; ============================================================================
; ge_p3_0(rdi=h)
; ----------------------------------------------------------------------------
; Purpose:   Sets extended point h to identity (0 : 1 : 1 : 0).
; Inputs:    rdi = ge_p3* h
; Return:    None (void)
; Clobbers:  rax, rdi
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p3_0:
    FN_PROLOGUE 0
    mov rbx, rdi
    lea rdi, [rbx + ge_p3.X]
    call fe_0
    lea rdi, [rbx + ge_p3.Y]
    call fe_1
    lea rdi, [rbx + ge_p3.Z]
    call fe_1
    lea rdi, [rbx + ge_p3.T]
    call fe_0
    FN_EPILOGUE 0

; ============================================================================
; ge_p2_0(rdi=h)
; ----------------------------------------------------------------------------
; Purpose:   Sets projective point h to identity (0 : 1 : 1).
; Inputs:    rdi = ge_p2* h
; Return:    None (void)
; Clobbers:  rax, rdi
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p2_0:
    FN_PROLOGUE 0
    mov rbx, rdi
    lea rdi, [rbx + ge_p2.X]
    call fe_0
    lea rdi, [rbx + ge_p2.Y]
    call fe_1
    lea rdi, [rbx + ge_p2.Z]
    call fe_1
    FN_EPILOGUE 0

; ============================================================================
; ge_p3_to_p2(rdi=r, rsi=p)
; ----------------------------------------------------------------------------
; Purpose:   Converts extended point p (ge_p3) to projective point r (ge_p2).
; Inputs:    rdi = ge_p2* r, rsi = const ge_p3* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p3_to_p2:
    FN_PROLOGUE 0
    mov rbx, rdi
    mov r12, rsi
    lea rdi, [rbx + ge_p2.X]
    lea rsi, [r12 + ge_p3.X]
    call fe_copy
    lea rdi, [rbx + ge_p2.Y]
    lea rsi, [r12 + ge_p3.Y]
    call fe_copy
    lea rdi, [rbx + ge_p2.Z]
    lea rsi, [r12 + ge_p3.Z]
    call fe_copy
    FN_EPILOGUE 0

; ============================================================================
; ge_p3_to_cached(rdi=r, rsi=p)
; ----------------------------------------------------------------------------
; Purpose:   Converts extended point p (ge_p3) to cached point r (ge_cached).
; Inputs:    rdi = ge_cached* r, rsi = const ge_p3* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p3_to_cached:
    FN_PROLOGUE 0
    mov rbx, rdi
    mov r12, rsi

    lea rdi, [rbx + ge_cached.YplusX]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_add

    lea rdi, [rbx + ge_cached.YminusX]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_sub

    lea rdi, [rbx + ge_cached.Z]
    lea rsi, [r12 + ge_p3.Z]
    call fe_copy

    lea rdi, [rbx + ge_cached.T2d]
    lea rsi, [r12 + ge_p3.T]
    lea rdx, [rel _fe_d2]
    call fe_mul

    FN_EPILOGUE 0

; ============================================================================
; ge_p1p1_to_p2(rdi=r, rsi=p)
; ----------------------------------------------------------------------------
; Purpose:   Converts completed point p (ge_p1p1) to projective r (ge_p2).
; Inputs:    rdi = ge_p2* r, rsi = const ge_p1p1* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p1p1_to_p2:
    FN_PROLOGUE 0
    mov rbx, rdi
    mov r12, rsi

    lea rdi, [rbx + ge_p2.X]
    lea rsi, [r12 + ge_p1p1.X]
    lea rdx, [r12 + ge_p1p1.T]
    call fe_mul

    lea rdi, [rbx + ge_p2.Y]
    lea rsi, [r12 + ge_p1p1.Y]
    lea rdx, [r12 + ge_p1p1.Z]
    call fe_mul

    lea rdi, [rbx + ge_p2.Z]
    lea rsi, [r12 + ge_p1p1.Z]
    lea rdx, [r12 + ge_p1p1.T]
    call fe_mul

    FN_EPILOGUE 0

; ============================================================================
; ge_p1p1_to_p3(rdi=r, rsi=p)
; ----------------------------------------------------------------------------
; Purpose:   Converts completed point p (ge_p1p1) to extended r (ge_p3).
; Inputs:    rdi = ge_p3* r, rsi = const ge_p1p1* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 0
; ============================================================================
ge_p1p1_to_p3:
    FN_PROLOGUE 0
    mov rbx, rdi
    mov r12, rsi

    lea rdi, [rbx + ge_p3.X]
    lea rsi, [r12 + ge_p1p1.X]
    lea rdx, [r12 + ge_p1p1.T]
    call fe_mul

    lea rdi, [rbx + ge_p3.Y]
    lea rsi, [r12 + ge_p1p1.Y]
    lea rdx, [r12 + ge_p1p1.Z]
    call fe_mul

    lea rdi, [rbx + ge_p3.Z]
    lea rsi, [r12 + ge_p1p1.Z]
    lea rdx, [r12 + ge_p1p1.T]
    call fe_mul

    lea rdi, [rbx + ge_p3.T]
    lea rsi, [r12 + ge_p1p1.X]
    lea rdx, [r12 + ge_p1p1.Y]
    call fe_mul

    FN_EPILOGUE 0

; ============================================================================
; ge_p2_dbl(rdi=r_p1p1, rsi=p_p2)
; ----------------------------------------------------------------------------
; Purpose:   Point doubling: r = 2 * p.
; Inputs:    rdi = ge_p1p1* r, rsi = const ge_p2* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 48 (t0)
; ============================================================================
ge_p2_dbl:
    FN_PROLOGUE 48
    mov rbx, rdi                ; r
    mov r12, rsi                ; p

    ; r.X = p.X^2 (XX)
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [r12 + ge_p2.X]
    call fe_sq

    ; r.Z = p.Y^2 (YY)
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [r12 + ge_p2.Y]
    call fe_sq

    ; r.T = 2 * p.Z^2 (B)
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [r12 + ge_p2.Z]
    call fe_sq2

    ; r.Y = p.X + p.Y
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [r12 + ge_p2.X]
    lea rdx, [r12 + ge_p2.Y]
    call fe_add

    ; t0 = (p.X + p.Y)^2
    lea rdi, [rbp + 0]
    lea rsi, [rbx + ge_p1p1.Y]
    call fe_sq

    ; r.Y = YY + XX (Z3)
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.X]
    call fe_add

    ; r.Z = YY - XX (Y3)
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.X]
    call fe_sub

    ; r.X = t0 - r.Y (X3)
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [rbp + 0]
    lea rdx, [rbx + ge_p1p1.Y]
    call fe_sub

    ; r.T = r.T - r.Z (T3)
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [rbx + ge_p1p1.T]
    lea rdx, [rbx + ge_p1p1.Z]
    call fe_sub

    FN_EPILOGUE 48

; ============================================================================
; ge_p3_dbl(rdi=r_p1p1, rsi=p_p3)
; ----------------------------------------------------------------------------
; Purpose:   Extended point doubling: r = 2 * p.
; Inputs:    rdi = ge_p1p1* r, rsi = const ge_p3* p
; Return:    None (void)
; Stack:     Tail-call to ge_p2_dbl (ge_p3 prefix == ge_p2)
; ============================================================================
ge_p3_dbl:
    jmp ge_p2_dbl

; ============================================================================
; ge_add(rdi=r_p1p1, rsi=p_p3, rdx=q_cached)
; ----------------------------------------------------------------------------
; Purpose:   Point addition: r = p + q.
; Inputs:    rdi = ge_p1p1* r, rsi = const ge_p3* p, rdx = const ge_cached* q
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 48 (t0)
; ============================================================================
ge_add:
    FN_PROLOGUE 48
    mov rbx, rdi                ; r
    mov r12, rsi                ; p
    mov r13, rdx                ; q

    ; r.X = p.Y + p.X
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_add

    ; r.Y = p.Y - p.X
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_sub

    ; r.Z = r.X * q.YplusX (A)
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [rbx + ge_p1p1.X]
    lea rdx, [r13 + ge_cached.YplusX]
    call fe_mul

    ; r.Y = r.Y * q.YminusX (B)
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [rbx + ge_p1p1.Y]
    lea rdx, [r13 + ge_cached.YminusX]
    call fe_mul

    ; r.T = q.T2d * p.T (C)
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [r13 + ge_cached.T2d]
    lea rdx, [r12 + ge_p3.T]
    call fe_mul

    ; r.X = p.Z * q.Z
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [r12 + ge_p3.Z]
    lea rdx, [r13 + ge_cached.Z]
    call fe_mul

    ; t0 = r.X + r.X (D = 2*Z1*Z2)
    lea rdi, [rbp + 0]
    lea rsi, [rbx + ge_p1p1.X]
    lea rdx, [rbx + ge_p1p1.X]
    call fe_add

    ; r.X = A - B
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.Y]
    call fe_sub

    ; r.Y = A + B
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.Y]
    call fe_add

    ; r.Z = D + C
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [rbp + 0]
    lea rdx, [rbx + ge_p1p1.T]
    call fe_add

    ; r.T = D - C
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [rbp + 0]
    lea rdx, [rbx + ge_p1p1.T]
    call fe_sub

    FN_EPILOGUE 48

; ============================================================================
; ge_sub(rdi=r_p1p1, rsi=p_p3, rdx=q_cached)
; ----------------------------------------------------------------------------
; Purpose:   Point subtraction: r = p - q.
; Inputs:    rdi = ge_p1p1* r, rsi = const ge_p3* p, rdx = const ge_cached* q
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE 48 (t0)
; ============================================================================
ge_sub:
    FN_PROLOGUE 48
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx

    ; r.X = p.Y + p.X
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_add

    ; r.Y = p.Y - p.X
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [r12 + ge_p3.Y]
    lea rdx, [r12 + ge_p3.X]
    call fe_sub

    ; r.Z = r.X * q.YminusX (A)
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [rbx + ge_p1p1.X]
    lea rdx, [r13 + ge_cached.YminusX]
    call fe_mul

    ; r.Y = r.Y * q.YplusX (B)
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [rbx + ge_p1p1.Y]
    lea rdx, [r13 + ge_cached.YplusX]
    call fe_mul

    ; r.T = q.T2d * p.T (C)
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [r13 + ge_cached.T2d]
    lea rdx, [r12 + ge_p3.T]
    call fe_mul

    ; r.X = p.Z * q.Z
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [r12 + ge_p3.Z]
    lea rdx, [r13 + ge_cached.Z]
    call fe_mul

    ; t0 = r.X + r.X (D)
    lea rdi, [rbp + 0]
    lea rsi, [rbx + ge_p1p1.X]
    lea rdx, [rbx + ge_p1p1.X]
    call fe_add

    ; r.X = A - B
    lea rdi, [rbx + ge_p1p1.X]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.Y]
    call fe_sub

    ; r.Y = A + B
    lea rdi, [rbx + ge_p1p1.Y]
    lea rsi, [rbx + ge_p1p1.Z]
    lea rdx, [rbx + ge_p1p1.Y]
    call fe_add

    ; r.Z = D - C
    lea rdi, [rbx + ge_p1p1.Z]
    lea rsi, [rbp + 0]
    lea rdx, [rbx + ge_p1p1.T]
    call fe_sub

    ; r.T = D + C
    lea rdi, [rbx + ge_p1p1.T]
    lea rsi, [rbp + 0]
    lea rdx, [rbx + ge_p1p1.T]
    call fe_add

    FN_EPILOGUE 48

; ============================================================================
; ge_tobytes(rdi=out32, rsi=p_p2) / ge_p3_tobytes(rdi=out32, rsi=p_p3)
; ----------------------------------------------------------------------------
; Purpose:   Compresses point (X:Y:Z) into 32-byte RFC 8032 encoding.
; Inputs:    rdi = uint8_t out[32], rsi = const ge_p2* / ge_p3* p
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_GE_TOBYTES (160 bytes)
;   [rbp +   0] : recip (40B)
;   [rbp +  40] : x     (40B)
;   [rbp +  80] : y     (40B)
; ============================================================================
ge_p3_tobytes:
ge_tobytes:
    FN_PROLOGUE KEX_FRAME_GE_TOBYTES
    mov rbx, rdi                ; out32
    mov r12, rsi                ; p

    lea rdi, [rbp + 0]
    lea rsi, [r12 + ge_p2.Z]
    call fe_invert

    lea rdi, [rbp + 40]
    lea rsi, [r12 + ge_p2.X]
    lea rdx, [rbp + 0]
    call fe_mul

    lea rdi, [rbp + 80]
    lea rsi, [r12 + ge_p2.Y]
    lea rdx, [rbp + 0]
    call fe_mul

    mov rdi, rbx
    lea rsi, [rbp + 80]
    call fe_tobytes

    lea rdi, [rbp + 40]
    call fe_isnegative
    shl eax, 7
    xor [rbx + 31], al

    FN_EPILOGUE KEX_FRAME_GE_TOBYTES

; ============================================================================
; ge_frombytes_negate_vartime(rdi=h_p3, rsi=in32) -> rax = 0 or -1
; ----------------------------------------------------------------------------
; Purpose:   Decompresses 32-byte Ed25519 point and negates X so h = -P.
;            Enforces canonical y < p and non-zero x when sign bit is 1.
; Inputs:    rdi = ge_p3* h, rsi = const uint8_t in[32]
; Return:    rax = 0 on valid point, -1 on invalid encoding
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_GE_FROMBYTES (256 bytes)
;   [rbp +   0] : u     (40B)
;   [rbp +  40] : v     (40B)
;   [rbp +  80] : v3    (40B)
;   [rbp + 120] : vxx   (40B)
;   [rbp + 160] : check (40B)
;   [rbp + 200] : tmp32 (32B)
; ============================================================================
ge_frombytes_negate_vartime:
    FN_PROLOGUE KEX_FRAME_GE_FROMBYTES
    mov rbx, rdi                ; h
    mov r12, rsi                ; in32

    ; h.Y = fe_frombytes(in32)
    lea rdi, [rbx + ge_p3.Y]
    mov rsi, r12
    call fe_frombytes

    ; Verify canonical y < p
    lea rdi, [rbp + 200]
    lea rsi, [rbx + ge_p3.Y]
    call fe_tobytes
    mov al, [r12 + 31]
    and al, 0x7f
    cmp al, [rbp + 200 + 31]
    jne .invalid
    mov rax, [r12 + 0]
    xor rax, [rbp + 200 + 0]
    mov rcx, [r12 + 8]
    xor rcx, [rbp + 200 + 8]
    or rax, rcx
    mov rcx, [r12 + 16]
    xor rcx, [rbp + 200 + 16]
    or rax, rcx
    mov rcx, [r12 + 24]
    xor rcx, [rbp + 200 + 24]
    btr rcx, 63
    or rax, rcx
    jnz .invalid

    ; h.Z = 1
    lea rdi, [rbx + ge_p3.Z]
    call fe_1

    ; u = h.Y^2 - 1
    lea rdi, [rbp + 0]
    lea rsi, [rbx + ge_p3.Y]
    call fe_sq

    ; v = d * u + 1
    lea rdi, [rbp + 40]
    lea rsi, [rbp + 0]
    lea rdx, [rel _fe_d]
    call fe_mul

    lea rdi, [rbp + 160]
    call fe_1

    lea rdi, [rbp + 0]
    lea rsi, [rbp + 0]
    lea rdx, [rbp + 160]
    call fe_sub                 ; u = y^2 - 1

    lea rdi, [rbp + 40]
    lea rsi, [rbp + 40]
    lea rdx, [rbp + 160]
    call fe_add                 ; v = d*y^2 + 1

    ; v3 = v^3
    lea rdi, [rbp + 80]
    lea rsi, [rbp + 40]
    call fe_sq
    lea rdi, [rbp + 80]
    lea rsi, [rbp + 80]
    lea rdx, [rbp + 40]
    call fe_mul

    ; vxx = v3^2 * v = v^7
    lea rdi, [rbp + 120]
    lea rsi, [rbp + 80]
    call fe_sq
    lea rdi, [rbp + 120]
    lea rsi, [rbp + 120]
    lea rdx, [rbp + 40]
    call fe_mul

    ; check = u * v^7
    lea rdi, [rbp + 160]
    lea rsi, [rbp + 120]
    lea rdx, [rbp + 0]
    call fe_mul

    ; check = (u * v^7)^((p-5)/8)
    lea rdi, [rbp + 160]
    lea rsi, [rbp + 160]
    call fe_pow22523

    ; h.X = u * v^3 * check
    lea rdi, [rbx + ge_p3.X]
    lea rsi, [rbp + 80]
    lea rdx, [rbp + 0]
    call fe_mul
    lea rdi, [rbx + ge_p3.X]
    lea rsi, [rbx + ge_p3.X]
    lea rdx, [rbp + 160]
    call fe_mul

    ; vxx = h.X^2 * v
    lea rdi, [rbp + 120]
    lea rsi, [rbx + ge_p3.X]
    call fe_sq
    lea rdi, [rbp + 120]
    lea rsi, [rbp + 120]
    lea rdx, [rbp + 40]
    call fe_mul

    ; check = vxx - u
    lea rdi, [rbp + 160]
    lea rsi, [rbp + 120]
    lea rdx, [rbp + 0]
    call fe_sub

    lea rdi, [rbp + 160]
    call fe_iszero
    test rax, rax
    jnz .root_ok

    ; check = vxx + u
    lea rdi, [rbp + 160]
    lea rsi, [rbp + 120]
    lea rdx, [rbp + 0]
    call fe_add

    lea rdi, [rbp + 160]
    call fe_iszero
    test rax, rax
    jz .invalid

    ; h.X *= sqrt(-1)
    lea rdi, [rbx + ge_p3.X]
    lea rsi, [rbx + ge_p3.X]
    lea rdx, [rel _fe_sqrtm1]
    call fe_mul

.root_ok:
    movzx r13d, byte [r12 + 31]
    shr r13d, 7                 ; sign bit

    ; Check x == 0 && sign == 1 -> invalid per RFC 8032 §5.1.3
    lea rdi, [rbx + ge_p3.X]
    call fe_iszero
    test rax, rax
    jz .check_sign
    test r13d, r13d
    jnz .invalid

.check_sign:
    lea rdi, [rbx + ge_p3.X]
    call fe_isnegative
    cmp eax, r13d
    jne .compute_t
    lea rdi, [rbx + ge_p3.X]
    lea rsi, [rbx + ge_p3.X]
    call fe_neg

.compute_t:
    lea rdi, [rbx + ge_p3.T]
    lea rsi, [rbx + ge_p3.X]
    lea rdx, [rbx + ge_p3.Y]
    call fe_mul

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_GE_FROMBYTES

.invalid:
    mov rax, -1
    FN_EPILOGUE KEX_FRAME_GE_FROMBYTES

; ============================================================================
; _ge_p3_cmov_table(rdi=out_p3, rsi=tbl_p3, rdx=idx)
; ----------------------------------------------------------------------------
; Purpose:   Constant-time 16-entry ge_p3 table lookup.
; Inputs:    rdi = ge_p3* out, rsi = const ge_p3 tbl[16], rdx = uint64_t idx
; Return:    None (void)
; Stack:     FN_PROLOGUE 0
; ============================================================================
_ge_p3_cmov_table:
    FN_PROLOGUE 0
    mov rbx, rdi                ; out
    mov r12, rsi                ; tbl
    mov r13, rdx                ; idx
    xor r14d, r14d              ; k = 0..15

.tbl_loop:
    xor r15d, r15d
    cmp r14, r13
    sete r15b                   ; r15 = (k == idx) ? 1 : 0

    imul rax, r14, GE_P3_SIZE
    lea rsi, [r12 + rax]

    lea rdi, [rbx + ge_p3.X]
    push rsi
    add rsi, ge_p3.X
    mov rdx, r15
    call fe_cmov
    pop rsi

    lea rdi, [rbx + ge_p3.Y]
    push rsi
    add rsi, ge_p3.Y
    mov rdx, r15
    call fe_cmov
    pop rsi

    lea rdi, [rbx + ge_p3.Z]
    push rsi
    add rsi, ge_p3.Z
    mov rdx, r15
    call fe_cmov
    pop rsi

    lea rdi, [rbx + ge_p3.T]
    add rsi, ge_p3.T
    mov rdx, r15
    call fe_cmov

    inc r14d
    cmp r14d, 16
    jl .tbl_loop

    FN_EPILOGUE 0

; ============================================================================
; ge_scalarmult_base(rdi=h_p3, rsi=a32)
; ----------------------------------------------------------------------------
; Purpose:   Constant-time fixed-base scalar multiplication h = [a]B using
;            a 4-bit window with constant-time 16-entry table lookup.
; Inputs:    rdi = ge_p3* h, rsi = const uint8_t a[32]
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_GE_SCALAR (2880 bytes)
;   [rbp +    0 .. 2559] : tbl[16] (16 * 160B)
;   [rbp + 2560 .. 2719] : tmp_p1p1 / cached (160B)
;   [rbp + 2720 .. 2879] : q_p3 (160B)
; ============================================================================
ge_scalarmult_base:
    FN_PROLOGUE KEX_FRAME_GE_SCALAR
    mov rbx, rdi                ; h
    mov r12, rsi                ; a32

    ; tbl[0] = identity
    lea rdi, [rbp + 0]
    call ge_p3_0

    ; tbl[1] = B
    lea rdi, [rbp + GE_P3_SIZE + ge_p3.X]
    lea rsi, [rel _ge_base_p3 + ge_p3.X]
    call fe_copy
    lea rdi, [rbp + GE_P3_SIZE + ge_p3.Y]
    lea rsi, [rel _ge_base_p3 + ge_p3.Y]
    call fe_copy
    lea rdi, [rbp + GE_P3_SIZE + ge_p3.Z]
    lea rsi, [rel _ge_base_p3 + ge_p3.Z]
    call fe_copy
    lea rdi, [rbp + GE_P3_SIZE + ge_p3.T]
    lea rsi, [rel _ge_base_p3 + ge_p3.T]
    call fe_copy

    ; Precompute B_cached in [rbp + 2720]
    lea rdi, [rbp + 2720]
    lea rsi, [rbp + GE_P3_SIZE]
    call ge_p3_to_cached

    ; tbl[k] = tbl[k-1] + B for k = 2..15
    mov r13d, 2
.build_tbl:
    imul rax, r13, GE_P3_SIZE
    lea r14, [rbp + rax]        ; &tbl[k]
    lea r15, [r14 - GE_P3_SIZE] ; &tbl[k-1]

    lea rdi, [rbp + 2560]
    mov rsi, r15
    lea rdx, [rbp + 2720]
    call ge_add

    mov rdi, r14
    lea rsi, [rbp + 2560]
    call ge_p1p1_to_p3

    inc r13d
    cmp r13d, 16
    jl .build_tbl

    ; h = identity
    mov rdi, rbx
    call ge_p3_0

    ; Process 64 nibbles from i = 63 down to 0
    mov r13d, 63
.nib_loop:
    ; 4 doublings
    mov r14d, 4
.dbl4:
    lea rdi, [rbp + 2560]
    mov rsi, rbx
    call ge_p3_dbl
    mov rdi, rbx
    lea rsi, [rbp + 2560]
    call ge_p1p1_to_p3
    dec r14d
    jnz .dbl4

    ; nibble = (a[i >> 1] >> ((i & 1) * 4)) & 0xF
    mov eax, r13d
    shr eax, 1
    movzx edx, byte [r12 + rax]
    mov ecx, r13d
    and ecx, 1
    shl ecx, 2
    shr edx, cl
    and edx, 0xF

    ; q_p3 = tbl[nibble] (constant-time)
    lea rdi, [rbp + 2720]
    lea rsi, [rbp + 0]
    call _ge_p3_cmov_table

    ; cached = ge_p3_to_cached(q_p3)
    lea rdi, [rbp + 2560]
    lea rsi, [rbp + 2720]
    call ge_p3_to_cached

    ; h = h + q_p3
    lea rdi, [rbp + 2720]
    mov rsi, rbx
    lea rdx, [rbp + 2560]
    call ge_add
    mov rdi, rbx
    lea rsi, [rbp + 2720]
    call ge_p1p1_to_p3

    dec r13d
    jns .nib_loop

    ; Zeroize table & scratch (360 qwords = 2880 bytes)
    KEX_ZERO_STACK_QWORDS 0, 360
    lfence

    FN_EPILOGUE KEX_FRAME_GE_SCALAR

; ============================================================================
; ge_double_scalarmult_vartime(rdi=r_p2, rsi=a32, rdx=A_p3, rcx=b32)
; ----------------------------------------------------------------------------
; Purpose:   Computes r = a*A + b*B (vartime Shamir's trick for verification).
; Inputs:    rdi = ge_p2* r, rsi = const uint8_t a[32],
;            rdx = const ge_p3* A, rcx = const uint8_t b[32]
; Return:    None (void)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_GE_DSCALAR (1152 bytes)
;   [rbp +   0 .. 159] : A_cached  (160B)
;   [rbp + 160 .. 319] : B_cached  (160B)
;   [rbp + 320 .. 479] : AB_cached (160B)
;   [rbp + 480 .. 639] : t_p3      (160B)
;   [rbp + 640 .. 799] : p1p1      (160B)
;   [rbp + 800 .. 959] : ab_p3     (160B)
;   [rbp + 960]        : r_p2 ptr  (8B)
;   [rbp + 968]        : a32 ptr   (8B)
;   [rbp + 976]        : b32 ptr   (8B)
; ============================================================================
ge_double_scalarmult_vartime:
    FN_PROLOGUE KEX_FRAME_GE_DSCALAR
    mov [rbp + 960], rdi
    mov [rbp + 968], rsi
    mov [rbp + 976], rcx
    mov rbx, rdx                ; A_p3

    ; A_cached
    lea rdi, [rbp + 0]
    mov rsi, rbx
    call ge_p3_to_cached

    ; B_cached
    lea rdi, [rbp + 160]
    lea rsi, [rel _ge_base_p3]
    call ge_p3_to_cached

    ; ab_p3 = A + B
    lea rdi, [rbp + 640]
    mov rsi, rbx
    lea rdx, [rbp + 160]
    call ge_add
    lea rdi, [rbp + 800]
    lea rsi, [rbp + 640]
    call ge_p1p1_to_p3

    ; AB_cached
    lea rdi, [rbp + 320]
    lea rsi, [rbp + 800]
    call ge_p3_to_cached

    ; t_p3 = identity
    lea rdi, [rbp + 480]
    call ge_p3_0

    mov r12d, 255               ; bit pos 255 down to 0
.shamir_loop:
    lea rdi, [rbp + 640]
    lea rsi, [rbp + 480]
    call ge_p3_dbl
    lea rdi, [rbp + 480]
    lea rsi, [rbp + 640]
    call ge_p1p1_to_p3

    mov eax, r12d
    shr eax, 3
    mov ecx, r12d
    and ecx, 7

    mov rsi, [rbp + 968]
    movzx r13d, byte [rsi + rax]
    shr r13d, cl
    and r13d, 1                 ; abit

    mov rsi, [rbp + 976]
    movzx r14d, byte [rsi + rax]
    shr r14d, cl
    and r14d, 1                 ; bbit

    shl r13d, 1
    or r13d, r14d               ; 2*abit + bbit in {0,1,2,3}
    jz .next_bit

    cmp r13d, 1
    je .add_b
    cmp r13d, 2
    je .add_a
    lea rdx, [rbp + 320]        ; AB_cached
    jmp .do_add
.add_a:
    lea rdx, [rbp + 0]          ; A_cached
    jmp .do_add
.add_b:
    lea rdx, [rbp + 160]        ; B_cached
.do_add:
    lea rdi, [rbp + 640]
    lea rsi, [rbp + 480]
    call ge_add
    lea rdi, [rbp + 480]
    lea rsi, [rbp + 640]
    call ge_p1p1_to_p3

.next_bit:
    dec r12d
    jns .shamir_loop

    mov rdi, [rbp + 960]
    lea rsi, [rbp + 480]
    call ge_p3_to_p2

    FN_EPILOGUE KEX_FRAME_GE_DSCALAR

; ============================================================================
; ed25519_keygen(rdi=pk32, rsi=sk32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Derives 32-byte Ed25519 public key from 32-byte secret seed.
; Inputs:    rdi = uint8_t pk[32], rsi = const uint8_t sk[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_ED_KEYGEN (320 bytes)
;   [rbp +   0 ..  63] : az[64]
;   [rbp +  64 .. 223] : A_p3 (160B)
; ============================================================================
ed25519_keygen:
    test rdi, rdi
    jz .err
    test rsi, rsi
    jz .err

    FN_PROLOGUE KEX_FRAME_ED_KEYGEN
    mov rbx, rdi                ; pk32
    mov r12, rsi                ; sk32

    mov rdi, r12
    mov rsi, 32
    lea rdx, [rbp + 0]
    call kex_sha512_hash

    and byte [rbp + 0], 0xf8
    and byte [rbp + 31], 0x3f
    or  byte [rbp + 31], 0x40

    lea rdi, [rbp + 64]
    lea rsi, [rbp + 0]
    call ge_scalarmult_base

    mov rdi, rbx
    lea rsi, [rbp + 64]
    call ge_p3_tobytes

    KEX_ZERO_STACK_QWORDS 0, 28
    lfence

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_ED_KEYGEN
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; ed25519_sign(rdi=sig64, rsi=msg, rdx=mlen, rcx=sk32, r8=pk32) -> rax
; ----------------------------------------------------------------------------
; Purpose:   Signs `msg[0..mlen)` using Ed25519 (RFC 8032 §5.1.6).
; Inputs:    rdi = uint8_t sig[64], rsi = const uint8_t* msg, rdx = size_t mlen,
;            rcx = const uint8_t sk[32], r8 = const uint8_t pk[32]
; Return:    rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (-1)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_ED_SIGN (512 bytes)
;   [rbp +   0 ..  63] : az[64]
;   [rbp +  64 .. 127] : nonce[64] / hram[64]
;   [rbp + 128 .. 159] : r[32]
;   [rbp + 160 .. 191] : k[32]
;   [rbp + 192 .. 415] : sha512_ctx (224B)
;   [rbp + 416]        : sig64 (8B)
;   [rbp + 424]        : msg   (8B)
;   [rbp + 432]        : mlen  (8B)
;   [rbp + 440]        : pk32  (8B)
;   Note: R_p3 (160B) reuses [rbp + 192 .. 351] after sha512_ctx is done?
;   Better: R_p3 is only needed before second hash, so we can put R_p3 at
;   [rbp + 192 .. 351] after sha512_ctx? Wait: kex_sha512_ctx is 224B, so
;   reusing [rbp + 192 .. 351] for R_p3 between the two hashes is completely
;   safe!
; ============================================================================
ed25519_sign:
    test rdi, rdi
    jz .err
    test rcx, rcx
    jz .err
    test r8, r8
    jz .err
    test rdx, rdx
    jz .args_ok
    test rsi, rsi
    jz .err
.args_ok:
    FN_PROLOGUE KEX_FRAME_ED_SIGN
    mov [rbp + 416], rdi        ; sig64
    mov [rbp + 424], rsi        ; msg
    mov [rbp + 432], rdx        ; mlen
    mov [rbp + 440], r8         ; pk32

    ; az = SHA512(sk32)
    mov rdi, rcx
    mov rsi, 32
    lea rdx, [rbp + 0]
    call kex_sha512_hash

    and byte [rbp + 0], 0xf8
    and byte [rbp + 31], 0x3f
    or  byte [rbp + 31], 0x40

    ; nonce = SHA512(az[32..63] || msg)
    lea rdi, [rbp + 192]
    call kex_sha512_init
    lea rdi, [rbp + 192]
    lea rsi, [rbp + 32]
    mov rdx, 32
    call kex_sha512_update
    lea rdi, [rbp + 192]
    mov rsi, [rbp + 424]
    mov rdx, [rbp + 432]
    call kex_sha512_update
    lea rdi, [rbp + 192]
    lea rsi, [rbp + 64]
    call kex_sha512_final

    ; r = sc_reduce(nonce)
    lea rdi, [rbp + 128]
    lea rsi, [rbp + 64]
    call sc_reduce

    ; R = [r]B -> sig64[0..31]
    lea rdi, [rbp + 192]
    lea rsi, [rbp + 128]
    call ge_scalarmult_base
    mov rdi, [rbp + 416]
    lea rsi, [rbp + 192]
    call ge_p3_tobytes

    ; hram = SHA512(R || pk32 || msg)
    lea rdi, [rbp + 192]
    call kex_sha512_init
    lea rdi, [rbp + 192]
    mov rsi, [rbp + 416]
    mov rdx, 32
    call kex_sha512_update
    lea rdi, [rbp + 192]
    mov rsi, [rbp + 440]
    mov rdx, 32
    call kex_sha512_update
    lea rdi, [rbp + 192]
    mov rsi, [rbp + 424]
    mov rdx, [rbp + 432]
    call kex_sha512_update
    lea rdi, [rbp + 192]
    lea rsi, [rbp + 64]
    call kex_sha512_final

    ; k = sc_reduce(hram)
    lea rdi, [rbp + 160]
    lea rsi, [rbp + 64]
    call sc_reduce

    ; S = (k * az[0..31] + r) mod l -> sig64[32..63]
    mov rdi, [rbp + 416]
    add rdi, 32
    lea rsi, [rbp + 160]
    lea rdx, [rbp + 0]
    lea rcx, [rbp + 128]
    call sc_muladd

    KEX_ZERO_STACK_QWORDS 0, 52
    lfence

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_ED_SIGN
.err:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; ed25519_verify(rdi=sig64, rsi=msg, rdx=mlen, rcx=pk32) -> rax = status
; ----------------------------------------------------------------------------
; Purpose:   Verifies Ed25519 signature per RFC 8032 §5.1.7.
; Inputs:    rdi = const uint8_t sig[64], rsi = const uint8_t* msg,
;            rdx = size_t mlen, rcx = const uint8_t pk[32]
; Return:    rax = AEGIS_OK (0), AEGIS_ERR_INVAL (-1), or AEGIS_ERR_AUTH (-13)
; Clobbers:  rax, rcx, rdx, r8, r9, r10, r11
; Stack:     FN_PROLOGUE KEX_FRAME_ED_VERIFY (512 bytes)
;   [rbp +   0 .. 159] : A_p3 (160B)
;   [rbp + 160 .. 223] : h64  (64B)
;   [rbp + 224 .. 255] : h32  (32B)
;   [rbp + 256 .. 479] : sha512_ctx (224B) / R_p2 (120B) + rcheck (32B)
; ============================================================================
ed25519_verify:
    test rdi, rdi
    jz .err_inval
    test rcx, rcx
    jz .err_inval
    test rdx, rdx
    jz .args_ok
    test rsi, rsi
    jz .err_inval
.args_ok:
    FN_PROLOGUE KEX_FRAME_ED_VERIFY
    mov rbx, rdi                ; sig64
    mov r12, rsi                ; msg
    mov r13, rdx                ; mlen
    mov r14, rcx                ; pk32

    ; Check S < l
    lea rdi, [rbx + 32]
    call sc_is_canonical
    test rax, rax
    jz .err_auth

    ; Decode A = -pk
    lea rdi, [rbp + 0]
    mov rsi, r14
    call ge_frombytes_negate_vartime
    test rax, rax
    jnz .err_auth

    ; h64 = SHA512(R || pk || msg)
    lea rdi, [rbp + 256]
    call kex_sha512_init
    lea rdi, [rbp + 256]
    mov rsi, rbx
    mov rdx, 32
    call kex_sha512_update
    lea rdi, [rbp + 256]
    mov rsi, r14
    mov rdx, 32
    call kex_sha512_update
    lea rdi, [rbp + 256]
    mov rsi, r12
    mov rdx, r13
    call kex_sha512_update
    lea rdi, [rbp + 256]
    lea rsi, [rbp + 160]
    call kex_sha512_final

    ; h32 = sc_reduce(h64)
    lea rdi, [rbp + 224]
    lea rsi, [rbp + 160]
    call sc_reduce

    ; R_p2 = h*(-pk) + S*B
    lea rdi, [rbp + 256]
    lea rsi, [rbp + 224]
    lea rdx, [rbp + 0]
    lea rcx, [rbx + 32]
    call ge_double_scalarmult_vartime

    ; rcheck = ge_tobytes(R_p2) at [rbp + 384]
    lea rdi, [rbp + 384]
    lea rsi, [rbp + 256]
    call ge_tobytes

    ; Constant-time compare rcheck vs sig[0..31]
    lea rdi, [rbp + 384]
    mov rsi, rbx
    mov rdx, 32
    call aegis_consttime_eq
    cmp rax, 1
    jne .err_auth

    xor eax, eax
    FN_EPILOGUE KEX_FRAME_ED_VERIFY

.err_auth:
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE KEX_FRAME_ED_VERIFY

.err_inval:
    mov rax, AEGIS_ERR_INVAL
    ret
