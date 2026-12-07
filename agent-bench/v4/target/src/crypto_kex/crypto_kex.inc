; ============================================================================
; src/crypto_kex/crypto_kex.inc — Curve25519 / X25519 / Ed25519 Definitions
; ============================================================================
; Module       : crypto_kex (Worker w2)
; ISA Baseline : x86-64 + SSE2 only (NASM win64 / elf64 dual-ABI)
;
; Field Element Representation (fe25519):
;   Elements of GF(p), p = 2^255 - 19, are stored in 5 x 64-bit unsigned limbs
;   in little-endian radix 2^51:
;       f = f0 + f1 * 2^51 + f2 * 2^102 + f3 * 2^153 + f4 * 2^204
;   Total size: 40 bytes (5 qwords).
;
; Carry Invariants:
;   - Canonical reduced form: each limb f_i in [0, 2^51 - 1], and total < p.
;   - Normalized working form (output of fe_add, fe_sub, fe_neg, fe_mul,
;     fe_sq, fe_mul121666, fe_frombytes):
;     each limb f_i in [0, 2^51 + 2^14) (strictly < 2^52).
;   - Multiplication input invariant: limbs < 2^53. Because 19 * 2^53 < 2^58,
;     each partial product f_i * (19 * g_j) < 2^111, and summing 5 terms is
;     < 2^114 << 2^128, guaranteeing zero 128-bit accumulator overflow and
;     guaranteeing carries (sum >> 51) < 2^63 fit in a single 64-bit register.
;   - Subtraction bias: fe_sub / fe_neg add 16*p in 5x51 limbs:
;       16*p_0     = 16 * (2^51 - 19) = 0x7fffffffffffed0
;       16*p_{1..4}= 16 * (2^51 - 1)  = 0x7ffffffffffff0
;     Guarantees positive limbs for any subtrahend with limbs < 2^55.
;
; Extended Twisted Edwards Curve (Ed25519):
;   Curve equation : -x^2 + y^2 = 1 + d * x^2 * y^2 (mod p)
;   d              = -121665 / 121666 (mod p)
;   Group order l  = 2^252 + 27742317777372353535851937790883648493
;                    0x1000000000000000000000000000000014def9dea2f79cd65812631a5cf5d3ed
;   Extended coords: (X : Y : Z : T) where x = X/Z, y = Y/Z, x*y = T/Z.
;
; Stack Frame Scratch Requirements (16-byte aligned, multiples of 16):
;   fe_mul / fe_sq      :   64 bytes
;   fe_invert / pow2523 :  320 bytes
;   fe_tobytes / reduce :   48 bytes
;   x25519_scalarmult   :  448 bytes (clamped scalar + ladder state + zeroized)
;   kex_sha512_compress :  768 bytes (80-word schedule W[640] + locals)
;   sc_reduce           :  192 bytes (64-byte input + Barrett intermediates)
;   sc_muladd           :   96 bytes (512-bit product + sum before sc_reduce)
;   ge_scalarmult_base  : 2880 bytes (16-entry ge_p3 table[2560] + scratch)
;   ge_double_scalarmult: 1152 bytes (4-entry table + p1p1/p3 scratch)
;   ed25519_keygen      :  320 bytes
;   ed25519_sign        :  512 bytes
;   ed25519_verify      :  512 bytes
; ============================================================================
%ifndef AEGIS_CRYPTO_KEX_INC
%define AEGIS_CRYPTO_KEX_INC

; ----------------------------------------------------------------------------
; Field and Curve Sizes
; ----------------------------------------------------------------------------
%define FE25519_LIMBS           5
%define FE25519_SIZE            40

%define FE_MASK51               0x0007ffffffffffff
%define FE_P0_LIMB              0x0007ffffffffffed    ; 2^51 - 19
%define FE_PN_LIMB              0x0007ffffffffffff    ; 2^51 - 1

; 16*p bias constants in 51-bit limbs for branchless subtraction
%define FE_BIAS16_P0            0x007ffffffffffed0    ; 16 * (2^51 - 19)
%define FE_BIAS16_PN            0x007ffffffffffff0    ; 16 * (2^51 - 1)

; 2*p bias constants in 51-bit limbs
%define FE_BIAS2_P0             0x000fffffffffffda    ; 2 * (2^51 - 19)
%define FE_BIAS2_PN             0x000ffffffffffffe    ; 2 * (2^51 - 1)

; X25519 curve constant (A + 2) / 4 = (486662 + 2) / 4 = 121666
%define X25519_A24_PLUS         121666
%define X25519_A24_MINUS        121665

%define X25519_KEY_SIZE         32
%define X25519_SCALAR_SIZE      32
%define X25519_SHARED_SIZE      32

%define SC25519_SIZE            32
%define SC25519_WIDE_SIZE       64

%define ED25519_SK_SIZE         32
%define ED25519_PK_SIZE         32
%define ED25519_SIG_SIZE        64

%define KEX_SHA512_BLOCK_SIZE   128
%define KEX_SHA512_DIGEST_SIZE  64

; ----------------------------------------------------------------------------
; Canonical Frame Sizes (multiples of 16 for FN_PROLOGUE)
; ----------------------------------------------------------------------------
%define KEX_FRAME_FE_MUL        64
%define KEX_FRAME_FE_INVERT     320
%define KEX_FRAME_FE_TOBYTES    48
%define KEX_FRAME_X25519        448
%define KEX_FRAME_SHA512_BLK    768
%define KEX_FRAME_SC_REDUCE     192
%define KEX_FRAME_SC_MULADD     96
%define KEX_FRAME_GE_FROMBYTES  256
%define KEX_FRAME_GE_TOBYTES    160
%define KEX_FRAME_GE_ADD        384
%define KEX_FRAME_GE_DBL        256
%define KEX_FRAME_GE_SCALAR     2880
%define KEX_FRAME_GE_DSCALAR    1152
%define KEX_FRAME_ED_KEYGEN     320
%define KEX_FRAME_ED_SIGN       512
%define KEX_FRAME_ED_VERIFY     512

; ----------------------------------------------------------------------------
; Struct: fe25519 (40 bytes) — 5 x 51-bit limbs mod 2^255 - 19
; ----------------------------------------------------------------------------
struc fe25519
    .l0:    resq 1
    .l1:    resq 1
    .l2:    resq 1
    .l3:    resq 1
    .l4:    resq 1
endstruc

; ----------------------------------------------------------------------------
; Struct: ge_p2 (120 bytes) — Projective point (X : Y : Z)
; ----------------------------------------------------------------------------
struc ge_p2
    .X:     resb FE25519_SIZE
    .Y:     resb FE25519_SIZE
    .Z:     resb FE25519_SIZE
endstruc
%define GE_P2_SIZE              120

; ----------------------------------------------------------------------------
; Struct: ge_p3 (160 bytes) — Extended point (X : Y : Z : T)
; ----------------------------------------------------------------------------
struc ge_p3
    .X:     resb FE25519_SIZE
    .Y:     resb FE25519_SIZE
    .Z:     resb FE25519_SIZE
    .T:     resb FE25519_SIZE
endstruc
%define GE_P3_SIZE              160

; ----------------------------------------------------------------------------
; Struct: ge_p1p1 (160 bytes) — Completed point ((X:Z), (Y:T))
; ----------------------------------------------------------------------------
struc ge_p1p1
    .X:     resb FE25519_SIZE
    .Y:     resb FE25519_SIZE
    .Z:     resb FE25519_SIZE
    .T:     resb FE25519_SIZE
endstruc
%define GE_P1P1_SIZE            160

; ----------------------------------------------------------------------------
; Struct: ge_precomp (120 bytes) — Affine precomputed (y+x, y-x, 2dxy)
; ----------------------------------------------------------------------------
struc ge_precomp
    .yplusx:  resb FE25519_SIZE
    .yminusx: resb FE25519_SIZE
    .xy2d:    resb FE25519_SIZE
endstruc
%define GE_PRECOMP_SIZE         120

; ----------------------------------------------------------------------------
; Struct: ge_cached (160 bytes) — Cached point (Y+X, Y-X, Z, 2dT)
; ----------------------------------------------------------------------------
struc ge_cached
    .YplusX:  resb FE25519_SIZE
    .YminusX: resb FE25519_SIZE
    .Z:       resb FE25519_SIZE
    .T2d:     resb FE25519_SIZE
endstruc
%define GE_CACHED_SIZE          160

; ----------------------------------------------------------------------------
; Struct: kex_sha512_ctx (224 bytes) — Streaming SHA-512 state
; ----------------------------------------------------------------------------
struc kex_sha512_ctx
    .state:    resq 8           ; 64 bytes: H0..H7
    .count_lo: resq 1           ;  8 bytes: total input bytes (low 64 bits)
    .count_hi: resq 1           ;  8 bytes: total input bytes (high 64 bits)
    .buflen:   resq 1           ;  8 bytes: buffered bytes in [0, 127]
    .pad:      resq 1           ;  8 bytes: 16-byte alignment padding
    .buf:      resb 128         ; 128 bytes: partial block buffer
endstruc
%define KEX_SHA512_CTX_SIZE     224

; ----------------------------------------------------------------------------
; Constants for Scalar Group Order l (4 x 64-bit little-endian limbs)
; l = 2^252 + 27742317777372353535851937790883648493
;   = 0x1000000000000000000000000000000014def9dea2f79cd65812631a5cf5d3ed
; ----------------------------------------------------------------------------
%define SC_L0                   0x5812631a5cf5d3ed
%define SC_L1                   0x14def9dea2f79cd6
%define SC_L2                   0x0000000000000000
%define SC_L3                   0x1000000000000000

; Barrett constant MU = floor(2^512 / l)
;   = 0x0fffffffffffffffffffffffffffffffeb2106215d086329a7ed9ce5a30a2c131b
%define SC_MU0                  0xed9ce5a30a2c131b
%define SC_MU1                  0x2106215d086329a7
%define SC_MU2                  0xffffffffffffffeb
%define SC_MU3                  0xffffffffffffffff
%define SC_MU4                  0x000000000000000f

; ----------------------------------------------------------------------------
; Helper Macro: Zeroize local stack region [rbp + off] of qword_cnt qwords
; Clobbers: rax, rcx
; ----------------------------------------------------------------------------
%macro KEX_ZERO_STACK_QWORDS 2
    xor rax, rax
    mov rcx, %2
%%zloop:
    mov qword [rbp + %1 + rcx*8 - 8], rax
    dec rcx
    jnz %%zloop
%endmacro

%endif
